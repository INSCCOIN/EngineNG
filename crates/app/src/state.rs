//! Data behind the UI, and the background work it starts.
use engineng_core::{design::*, install::Paths, scan::*, sim, transplant::*, writer};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub paths: Paths,
    pub metric: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Settings { paths: Paths::default(), metric: false }
    }
}

pub fn config_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("ENGINENG_CONFIG") {
        return d.into();
    }
    let base = std::env::var_os("APPDATA").map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_default();
    base.join("EngineNG")
}

pub struct Message {
    pub ok: bool,
    pub text: String,
}

pub struct ScanJob {
    rx: mpsc::Receiver<Catalog>,
    pub done: Arc<AtomicUsize>,
    pub total: Arc<AtomicUsize>,
}

pub type SimResult = Result<sim::Report, String>;

pub struct State {
    pub settings: Settings,
    pub library: Library,
    saved: (Settings, Library),
    last_save: Instant,
    /// False when the library on disk could not be read, so it is never
    /// overwritten with an empty one.
    can_save: bool,
    pub catalog: Arc<Catalog>,
    pub scan: Option<ScanJob>,
    pub sounds: Vec<String>,
    pub report: Option<(EngineDesign, SimResult)>,
    sim_rx: Option<mpsc::Receiver<(EngineDesign, SimResult)>>,
    pub message: Option<Message>,
    pub applying: Option<(u64, Instant)>,
    /// Set when targets or designs changed since the last build.
    pub built: Option<Library>,
}

impl State {
    pub fn new() -> Self {
        let dir = config_dir();
        let mut message = None;
        let settings: Settings = std::fs::read_to_string(dir.join("settings.json")).ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let (library, can_save) = match Library::load(&dir.join("library.json")) {
            Ok(l) => (l, true),
            Err(e) => {
                message = Some(Message { ok: false, text: format!("Your library could not be read, so changes will not be saved. {e}") });
                (Library::default(), false)
            }
        };
        let mut s = State {
            saved: (settings.clone(), library.clone()),
            settings, library, can_save, message,
            last_save: Instant::now(),
            catalog: Arc::default(),
            scan: None, sounds: vec![], report: None, sim_rx: None, applying: None, built: None,
        };
        let found = engineng_core::install::detect();
        s.settings.paths.game = s.settings.paths.game.take().or(found.game);
        s.settings.paths.user = s.settings.paths.user.take().or(found.user);
        if s.settings.paths.game.is_some() || s.settings.paths.user.is_some() {
            s.start_scan();
        }
        s
    }

    pub fn say(&mut self, ok: bool, text: impl Into<String>) {
        self.message = Some(Message { ok, text: text.into() });
    }

    pub fn start_scan(&mut self) {
        let (tx, rx) = mpsc::channel();
        let (done, total) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (d, t, paths) = (done.clone(), total.clone(), self.settings.paths.clone());
        std::thread::spawn(move || {
            let c = scan(&paths, |a, b| {
                d.store(a, Ordering::Relaxed);
                t.store(b, Ordering::Relaxed);
            });
            let _ = tx.send(c);
        });
        self.scan = Some(ScanJob { rx, done, total });
    }

    /// Collect finished background work. Returns true while any is running.
    pub fn poll(&mut self, editing: Option<&EngineDesign>) -> bool {
        if let Some(job) = &self.scan {
            match job.rx.try_recv() {
                Ok(c) => {
                    self.sounds = c.parts.iter().filter(|p| p.kind == Some(Kind::Engine))
                        .filter_map(|p| Some(p.body().get("soundConfig")?.get("sampleName")?.as_str()?.to_string()))
                        .collect();
                    self.sounds.sort();
                    self.sounds.dedup();
                    self.catalog = Arc::new(c);
                    self.scan = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.scan = None;
                    self.say(false, "The scan stopped unexpectedly.");
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.sim_rx {
            match rx.try_recv() {
                Ok(r) => {
                    self.report = Some(r);
                    self.sim_rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.sim_rx = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(d) = editing {
            let stale = self.report.as_ref().is_none_or(|r| r.0 != *d);
            if stale && self.sim_rx.is_none() {
                let (tx, rx) = mpsc::channel();
                let d = d.clone();
                std::thread::spawn(move || {
                    let r = sim::simulate(&d);
                    let _ = tx.send((d, r));
                });
                self.sim_rx = Some(rx);
            }
        }
        if let (Some((id, since)), Some(user)) = (self.applying, &self.settings.paths.user) {
            if let Some((ok, text)) = writer::apply_status(user, id) {
                self.applying = None;
                self.say(ok, text);
            } else if since.elapsed().as_secs() > 12 {
                self.applying = None;
                self.say(false, "No answer from the game. Check that it is running with a vehicle spawned. After the first build, restart the game once so it loads EngineNG.");
            }
        }
        if self.last_save.elapsed().as_millis() > 800 {
            self.save();
        }
        self.scan.is_some() || self.sim_rx.is_some() || self.applying.is_some()
    }

    pub fn save(&mut self) {
        self.last_save = Instant::now();
        if !self.can_save || (self.saved.0 == self.settings && self.saved.1 == self.library) {
            return;
        }
        let dir = config_dir();
        let r = serde_json::to_string_pretty(&self.settings).map_err(std::io::Error::from)
            .and_then(|t| writer::write_atomic(&dir.join("settings.json"), t.as_bytes()))
            .and_then(|_| self.library.save(&dir.join("library.json")));
        match r {
            Ok(()) => self.saved = (self.settings.clone(), self.library.clone()),
            Err(e) => self.say(false, format!("Could not save your library: {e}")),
        }
    }

    pub fn donor(&self, item: &Item) -> Result<Donor, String> {
        match item {
            Item::Design(id) => {
                let d = self.library.engines.iter().find(|e| e.id == *id).ok_or("This design was deleted.")?;
                let r = match &self.report {
                    Some((x, Ok(r))) if x == d => r.clone(),
                    _ => sim::simulate(d)?,
                };
                Ok(donor_from_design(d, &r))
            }
            Item::Existing { namespace, part } => {
                let p = self.catalog.find(namespace, part).ok_or("This part is no longer installed.")?;
                donor_from_part(&self.catalog, p)
            }
        }
    }

    pub fn graft(&self, t: &Target) -> Result<Graft, String> {
        let host = self.catalog.find(&t.namespace, &t.host_part).ok_or("The recipient car's part is no longer installed.")?;
        graft(&self.catalog, host, &self.donor(&t.item)?)
    }

    pub fn build(&mut self) -> bool {
        if self.scan.is_some() {
            self.say(false, "Wait for the scan to finish, then build.");
            return false;
        }
        let Some(user) = self.settings.paths.user.clone() else {
            self.say(false, "Choose your BeamNG user folder in Setup first.");
            return false;
        };
        let mut grafts = Vec::new();
        for t in &self.library.targets {
            match self.graft(t) {
                Ok(g) if g.fit != Fit::Unsupported => grafts.push(g),
                Ok(g) => return self.fail(format!("{}: {}", t.host_part, g.notes.join(" "))),
                Err(e) => return self.fail(format!("{}: {e}", t.host_part)),
            }
        }
        match writer::build(&user, &grafts) {
            Ok(_) => {
                self.built = Some(self.library.clone());
                self.say(true, format!("Built {} part{}. Look for names starting with [NG] in the parts menu.", grafts.len(), if grafts.len() == 1 { "" } else { "s" }));
                true
            }
            Err(e) => self.fail(format!("Could not write the mod: {e}")),
        }
    }
    fn fail(&mut self, text: String) -> bool {
        self.say(false, format!("Nothing was built. {text}"));
        false
    }

    pub fn apply(&mut self, t: &Target) {
        if self.built.as_ref() != Some(&self.library) && !self.build() {
            return;
        }
        let Some(user) = self.settings.paths.user.clone() else { return };
        let id = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_millis() as u64);
        match self.graft(t).and_then(|g| writer::request_apply(&user, id, &g).map_err(|e| e.to_string())) {
            Ok(()) => {
                self.applying = Some((id, Instant::now()));
                self.say(true, "Sent to the game. Waiting for it to respawn your car...");
            }
            Err(e) => self.say(false, e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_build_and_reload() {
        let d = std::env::temp_dir().join(format!("engineng_app_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let car = d.join("user/mods/unpacked/testcar/vehicles/tcar");
        std::fs::create_dir_all(&car).unwrap();
        std::fs::write(car.join("e.jbeam"), r#"{"tcar_engine_a":{"slotType":"tcar_engine","information":{"name":"A"},
            "powertrain":[["type","name","inputName","inputIndex"],["combustionEngine","mainEngine","dummy",0]],
            "mainEngine":{"torque":[["rpm","torque"],[0,0],[5000,100]]}}}"#).unwrap();
        std::env::set_var("ENGINENG_CONFIG", d.join("cfg"));
        let mut s = State::new();
        s.settings.paths = Paths { game: None, user: Some(d.join("user")) };
        s.start_scan();
        while s.scan.is_some() {
            s.poll(None);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        s.library.engines.push(EngineDesign::default());
        s.library.targets.push(Target { namespace: "tcar".into(), host_part: "tcar_engine_a".into(), item: Item::Design("new_engine".into()), verified: false });
        assert!(s.build(), "{}", s.message.unwrap().text);
        let out = writer::mod_path(&d.join("user"));
        assert!(out.join("vehicles/tcar/engineng/engineng_parts.jbeam").is_file());
        assert!(out.join("lua/ge/extensions/engineng.lua").is_file());
        s.save();
        assert_eq!(State::new().library, s.library);
        // A broken target must not produce a partial build.
        s.library.targets[0].host_part = "gone".into();
        assert!(!s.build());
        // An unreadable library is reported and left alone.
        std::fs::write(d.join("cfg/library.json"), "oops").unwrap();
        let mut bad = State::new();
        assert!(!bad.message.as_ref().unwrap().ok);
        bad.library.engines.push(EngineDesign::default());
        bad.save();
        assert_eq!(std::fs::read_to_string(d.join("cfg/library.json")).unwrap(), "oops");
    }
}

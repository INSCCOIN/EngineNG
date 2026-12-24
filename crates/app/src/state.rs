//! Data behind the UI, and the background work it starts.
use engineng_core::{design::*, drivetrain::*, fleet, install::Paths, physics, scan::*, sim, transplant::*, writer};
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
    pub since: Instant,
    /// How long to show it. Problems stay until dismissed.
    pub seconds: f32,
}
impl Message {
    fn new(ok: bool, text: String) -> Self {
        Message { ok, text, since: Instant::now(), seconds: if ok { 8.0 } else { f32::MAX } }
    }
}

pub struct ScanJob {
    rx: mpsc::Receiver<Catalog>,
    pub done: Arc<AtomicUsize>,
    pub total: Arc<AtomicUsize>,
}

pub struct Built {
    pub library: Library,
    pub cars: Vec<fleet::CarBuild>,
    pub skipped: Vec<(String, fleet::Skipped)>,
}

pub struct BuildJob {
    rx: mpsc::Receiver<Result<Built, String>>,
    pub done: Arc<AtomicUsize>,
    pub total: Arc<AtomicUsize>,
    /// Drivetrain to apply in the game once built.
    then_apply: Option<String>,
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
    pub built: Option<Built>,
    pub build: Option<BuildJob>,
    /// Set for one frame when a build finishes.
    pub show_results: bool,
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
                message = Some(Message::new(false, format!("Your library could not be read, so changes will not be saved. {e}")));
                (Library::default(), false)
            }
        };
        let mut s = State {
            saved: (settings.clone(), library.clone()),
            settings, library, can_save, message,
            last_save: Instant::now(),
            catalog: Arc::default(),
            scan: None, sounds: vec![], report: None, sim_rx: None, applying: None, built: None, build: None, show_results: false,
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
        self.message = Some(Message::new(ok, text.into()));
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
        if let Some(job) = &self.build {
            let r = match job.rx.try_recv() {
                Ok(r) => Some(r),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err("The build stopped unexpectedly.".into())),
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(r) = r {
                let apply = self.build.take().unwrap().then_apply;
                match r {
                    Ok(b) => {
                        self.message = None;
                        self.built = Some(b);
                        match apply {
                            Some(id) => self.send(&id),
                            None => self.show_results = true,
                        }
                    }
                    Err(e) => self.say(false, format!("Nothing was made. {e}")),
                }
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
                self.say(false, "No answer from the game. Check that it is running with a vehicle spawned. The first time, restart the game once so it loads EngineNG.");
            }
        }
        if self.last_save.elapsed().as_millis() > 800 {
            self.save();
        }
        self.scan.is_some() || self.sim_rx.is_some() || self.build.is_some() || self.applying.is_some()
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

    /// Dyno curve in Nm for any engine block, if it is known yet.
    pub fn curve(&self, item: &Item) -> Option<(Vec<(f64, f64)>, f64, f64)> {
        match item {
            Item::Design(id) => {
                let d = self.library.engines.iter().find(|e| e.id == *id)?;
                match &self.report {
                    Some((x, Ok(r))) if x.id == *id => Some((r.curve(), d.idle_rpm, d.redline_rpm)),
                    _ => None,
                }
            }
            Item::Existing { namespace, part } => {
                let p = physics::resolve(&self.catalog, self.catalog.find(namespace, part)?)?;
                let c = p.torque();
                let max = p.max_rpm().or(c.last().map(|p| p.0))?;
                Some((c, 800.0, max))
            }
        }
    }

    pub fn is_current(&self) -> bool {
        self.built.as_ref().is_some_and(|b| b.library == self.library)
    }

    /// Make the mod in the background: every finished drivetrain, every car.
    pub fn start_build(&mut self, then_apply: Option<String>) {
        if self.build.is_some() {
            return;
        }
        if self.scan.is_some() {
            return self.say(false, "Still reading your cars. Try again in a moment.");
        }
        let Some(user) = self.settings.paths.user.clone() else {
            return self.say(false, "Choose your BeamNG user folder in Setup first.");
        };
        if fleet::cars(&self.catalog).is_empty() {
            return self.say(false, "No cars found. Check the game folder in Setup.");
        }
        let (tx, rx) = mpsc::channel();
        let (done, total) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (d, t, cat, lib) = (done.clone(), total.clone(), self.catalog.clone(), self.library.clone());
        std::thread::spawn(move || {
            let _ = tx.send(make(&cat, lib, &user, |a, b| {
                d.store(a, Ordering::Relaxed);
                t.store(b, Ordering::Relaxed);
            }));
        });
        self.build = Some(BuildJob { rx, done, total, then_apply });
    }

    /// Put a drivetrain in the car being driven, building first if needed.
    pub fn apply(&mut self, id: &str) {
        if self.is_current() { self.send(id) } else { self.start_build(Some(id.into())) }
    }

    fn send(&mut self, design: &str) {
        let (Some(user), Some(b)) = (&self.settings.paths.user, &self.built) else { return };
        let cars: Vec<_> = b.cars.iter().filter(|c| c.design == design).cloned().collect();
        if cars.is_empty() {
            return self.say(false, "This drivetrain is not finished, so it was left out of the mod.");
        }
        let id = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_millis() as u64);
        match writer::request_apply(user, id, &cars) {
            Ok(()) => {
                self.applying = Some((id, Instant::now()));
                self.say(true, "Sent to the game. Waiting for it to respawn your car...");
            }
            Err(e) => self.say(false, format!("Could not reach the game folder: {e}")),
        }
    }
}

fn donor(cat: &Catalog, lib: &Library, item: &Item) -> Result<Donor, String> {
    match item {
        Item::Design(id) => {
            let d = lib.engines.iter().find(|e| e.id == *id).ok_or("its engine was deleted")?;
            Ok(donor_from_design(d, &sim::simulate(d)?))
        }
        Item::Existing { namespace, part } => donor_from_part(cat, cat.find(namespace, part).ok_or("its engine is no longer installed")?),
    }
}

fn make(cat: &Catalog, library: Library, user: &std::path::Path, progress: impl Fn(usize, usize)) -> Result<Built, String> {
    let ready: Vec<&Drivetrain> = library.drivetrains.iter().filter(|d| d.plan().is_ok()).collect();
    if ready.is_empty() {
        return Err("Finish at least one drivetrain first.".into());
    }
    let (mut cars, mut skipped) = (Vec::new(), Vec::new());
    for (i, d) in ready.iter().enumerate() {
        let engine = d.plan().unwrap().engine;
        let donor = donor(cat, &library, &engine).map_err(|e| format!("{}: {e}", d.name))?;
        let (ok, no) = fleet::fit_all(cat, d, &donor, |a, b| progress(i * b + a, ready.len() * b))?;
        cars.extend(ok);
        skipped.extend(no.into_iter().map(|s| (d.id.clone(), s)));
    }
    if cars.is_empty() {
        return Err("None of your cars has a drivetrain that can be replaced.".into());
    }
    writer::build(user, &cars).map_err(|e| format!("Could not write the mod: {e}"))?;
    Ok(Built { library, cars, skipped })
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
        std::fs::write(car.join("e.jbeam"), r#"{"tcar":{"slotType":"main","slots":[["type","default","description"],["tcar_engine","tcar_engine_a","Engine"]]},"tcar_engine_a":{"slotType":"tcar_engine","information":{"name":"A"},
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
        s.library.drivetrains.push(Drivetrain::preset(Preset::Awd, "awd".into(), "AWD".into(), Item::Design("new_engine".into())));
        // Unfinished drivetrains are left out rather than blocking the rest.
        let mut half = Drivetrain::preset(Preset::Rwd, "half".into(), "Half".into(), Item::Design("new_engine".into()));
        half.links.clear();
        s.library.drivetrains.push(half);
        let finish = |s: &mut State| {
            while s.build.is_some() {
                s.poll(None);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        s.start_build(None);
        finish(&mut s);
        assert!(s.is_current(), "{}", s.message.unwrap().text);
        assert_eq!(s.built.as_ref().unwrap().cars.len(), 1);
        let out = writer::mod_path(&d.join("user"));
        assert!(out.join("vehicles/tcar/engineng/engineng_parts.jbeam").is_file());
        assert!(out.join("vehicles/tcar/engineng_awd.pc").is_file());
        assert!(out.join("lua/ge/extensions/engineng.lua").is_file());
        s.apply("awd");
        assert!(d.join("user/engineng/apply.json").is_file() && s.applying.is_some());
        s.save();
        assert_eq!(State::new().library, s.library);
        // A missing engine must not produce a partial build.
        s.library.engines.clear();
        s.start_build(None);
        finish(&mut s);
        assert!(!s.message.as_ref().unwrap().ok);
        // An unreadable library is reported and left alone.
        std::fs::write(d.join("cfg/library.json"), "oops").unwrap();
        let mut bad = State::new();
        assert!(!bad.message.as_ref().unwrap().ok);
        bad.library.engines.push(EngineDesign::default());
        bad.save();
        assert_eq!(std::fs::read_to_string(d.join("cfg/library.json")).unwrap(), "oops");
    }
}

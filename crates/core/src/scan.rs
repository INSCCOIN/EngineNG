//! Read-only scan of game content and mods into a searchable catalog.
use crate::{install::Paths, jbeam, physics, writer};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const MAX_FILE: u64 = 64 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Engine,
    ElectricMotor,
    Transmission,
    TransferCase,
    Differential,
}
impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Engine,
        Kind::ElectricMotor,
        Kind::Transmission,
        Kind::TransferCase,
        Kind::Differential,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Kind::Engine => "Engine",
            Kind::ElectricMotor => "Electric motor",
            Kind::Transmission => "Transmission",
            Kind::TransferCase => "Transfer case",
            Kind::Differential => "Differential",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Part {
    pub name: String,
    pub display: String,
    pub author: String,
    pub value: f64,
    pub slot_types: Vec<String>,
    /// Folder under `vehicles/`; `common` is visible to every car.
    pub namespace: String,
    pub file: String,
    pub source: usize,
    pub kind: Option<Kind>,
    /// One-line spec shown in the catalog, in metric and US units.
    pub spec: String,
    pub spec_us: String,
    raw: Box<str>,
}
impl Part {
    pub fn body(&self) -> Value {
        serde_json::from_str(&self.raw).expect("part bodies are stored as valid JSON")
    }
}

#[derive(Debug, Clone)]
pub struct Source {
    pub label: String,
    pub path: PathBuf,
    pub is_mod: bool,
}

#[derive(Debug, Default)]
pub struct Catalog {
    pub sources: Vec<Source>,
    pub parts: Vec<Part>,
    pub vehicles: BTreeMap<String, String>,
    pub problems: Vec<String>,
    /// Each car's default saved configuration.
    pub configs: BTreeMap<String, Config>,
    index: HashMap<(String, String), usize>,
}

/// The bits of a `.pc` file we use.
#[derive(Debug, Clone, Default)]
pub struct Config {
    pub main_part: Option<String>,
    pub parts: serde_json::Map<String, Value>,
    pub raw: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub name: String,
    pub allow: Vec<String>,
    pub default: String,
    /// Which table (`slots` / `slots2`) and row this came from.
    pub table: &'static str,
    pub row: usize,
}

fn strings(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => vec![],
    }
}

/// Column lookup for a JBeam table: header name -> index.
pub fn columns(table: &[Value]) -> HashMap<&str, usize> {
    let header = table.first().and_then(Value::as_array);
    header.into_iter().flatten().enumerate().filter_map(|(i, c)| Some((c.as_str()?, i))).collect()
}

pub fn slots(body: &Value) -> Vec<Slot> {
    let mut out = Vec::new();
    for table in ["slots", "slots2"] {
        let Some(rows) = body.get(table).and_then(Value::as_array) else { continue };
        let col = columns(rows);
        let name_col = *col.get(if table == "slots" { "type" } else { "name" }).unwrap_or(&0);
        let def_col = *col.get("default").unwrap_or(&if table == "slots" { 1 } else { 3 });
        let allow_col = *col.get("allowTypes").unwrap_or(&1);
        for (row, r) in rows.iter().enumerate().skip(1) {
            let Some(r) = r.as_array() else { continue };
            let Some(name) = r.get(name_col).and_then(Value::as_str) else { continue };
            let allow = if table == "slots" {
                vec![name.to_string()]
            } else {
                strings(r.get(allow_col))
            };
            let default = r.get(def_col).and_then(Value::as_str).unwrap_or("").to_string();
            out.push(Slot { name: name.into(), allow, default, table, row });
        }
    }
    out
}

/// Rows of the powertrain table as (type, name, input, options).
pub fn powertrain(body: &Value) -> Vec<(String, String, String, Option<&Value>)> {
    let Some(rows) = body.get("powertrain").and_then(Value::as_array) else { return vec![] };
    rows.iter()
        .skip(1)
        .filter_map(|r| {
            let r = r.as_array()?;
            let s = |i: usize| r.get(i).and_then(Value::as_str).map(String::from);
            Some((s(0)?, s(1)?, s(2).unwrap_or_default(), r.iter().skip(3).find(|x| x.is_object())))
        })
        .collect()
}

pub fn classify(body: &Value) -> Option<Kind> {
    let rows = powertrain(body);
    let has = |f: &dyn Fn(&str, &str) -> bool| rows.iter().any(|r| f(&r.0, &r.1));
    if has(&|t, _| t == "combustionEngine") {
        Some(Kind::Engine)
    } else if has(&|t, _| t == "electricMotor") {
        Some(Kind::ElectricMotor)
    } else if has(&|t, _| t.ends_with("Gearbox")) {
        Some(Kind::Transmission)
    } else if has(&|t, n| t == "splitShaft" || t == "rangeBox" || n.to_lowercase().contains("transfercase")) {
        Some(Kind::TransferCase)
    } else if has(&|t, _| t == "differential") {
        Some(Kind::Differential)
    } else {
        None
    }
}

/// Folder and part names end up in paths, so only plain ones are accepted.
pub fn safe_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "_-+. ".contains(c)) && !s.starts_with('.')
}

fn namespace_of(path: &str) -> Option<String> {
    let mut it = path.split('/');
    let first = it.next()?;
    let ns = it.next()?;
    it.next()?; // must be a file inside the folder
    (first.eq_ignore_ascii_case("vehicles") && safe_name(ns)).then(|| ns.to_string())
}

#[derive(Default)]
struct Loaded {
    parts: Vec<Part>,
    vehicles: Vec<(String, String)>,
    /// (car, configuration file name) named by info.json as the default.
    default_pc: Vec<(String, String)>,
    configs: Vec<((String, String), Config)>,
    problems: Vec<String>,
}

fn ingest(out: &mut Loaded, source: usize, label: &str, path: &str, bytes: &[u8]) {
    let Some(ns) = namespace_of(path) else { return };
    let text = jbeam::decode(bytes);
    if path.to_lowercase().ends_with("info.json") {
        if let Ok(v) = jbeam::parse(&text) {
            if let Some(pc) = v.get("default_pc").and_then(Value::as_str) {
                out.default_pc.push((ns.clone(), pc.trim_end_matches(".pc").to_lowercase()));
            }
            if let Some(n) = v.get("Name").and_then(Value::as_str) {
                let brand = v.get("Brand").and_then(Value::as_str).unwrap_or("");
                out.vehicles.push((ns, format!("{brand} {n}").trim().to_string()));
            }
        }
        return;
    }
    if path.to_lowercase().ends_with(".pc") {
        let stem = path.rsplit('/').next().unwrap_or("").to_lowercase();
        if let Ok(raw) = jbeam::parse(&text) {
            if let Some(Value::Object(parts)) = raw.get("parts") {
                let main_part = raw.get("mainPartName").and_then(Value::as_str).map(String::from);
                out.configs.push(((ns, stem.trim_end_matches(".pc").to_string()), Config { main_part, parts: parts.clone(), raw }));
            }
        }
        return;
    }
    let root = match jbeam::parse(&text) {
        Ok(v) => v,
        Err(e) => return out.problems.push(format!("{label}: {path}: {e}")),
    };
    let Value::Object(root) = root else { return };
    for (name, body) in root {
        let slot_types = strings(body.get("slotType"));
        if slot_types.is_empty() {
            continue;
        }
        let info = body.get("information");
        let get = |k| info.and_then(|i| i.get(k)).and_then(Value::as_str).unwrap_or("").to_string();
        let display = get("name");
        out.parts.push(Part {
            display: if display.is_empty() { name.clone() } else { display },
            author: get("authors"),
            value: info.and_then(|i| i.get("value")).and_then(Value::as_f64).unwrap_or(0.0),
            slot_types,
            namespace: ns.clone(),
            file: path.to_string(),
            source,
            kind: classify(&body),
            spec: String::new(),
            spec_us: String::new(),
            raw: body.to_string().into(),
            name,
        });
    }
}

fn wanted(path: &str) -> bool {
    let l = path.to_lowercase();
    l.starts_with("vehicles/") && (l.ends_with(".jbeam") || ((l.ends_with("/info.json") || l.ends_with(".pc")) && l.matches('/').count() == 2))
}

fn load_zip(idx: usize, src: &Source) -> Loaded {
    let mut out = Loaded::default();
    let opened = std::fs::File::open(&src.path)
        .map_err(|e| e.to_string())
        .and_then(|f| zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| e.to_string()));
    let mut z = match opened {
        Ok(z) => z,
        Err(e) => {
            out.problems.push(format!("{}: {e}", src.label));
            return out;
        }
    };
    for i in 0..z.len() {
        let mut f = match z.by_index(i) {
            Ok(f) => f,
            Err(e) => {
                out.problems.push(format!("{}: entry {i}: {e}", src.label));
                continue;
            }
        };
        let Ok(name) = f.name().map(|n| n.replace('\\', "/")) else { continue };
        if f.is_dir() || !wanted(&name) {
            continue;
        }
        let mut buf = Vec::new();
        match f.by_ref().take(MAX_FILE).read_to_end(&mut buf) {
            Ok(_) => ingest(&mut out, idx, &src.label, &name, &buf),
            Err(e) => out.problems.push(format!("{}: {name}: {e}", src.label)),
        }
    }
    out
}

fn load_dir(idx: usize, src: &Source) -> Loaded {
    fn walk(dir: &Path, rel: &str, depth: usize, files: &mut Vec<(String, PathBuf)>) {
        if depth > 12 {
            return;
        }
        let mut entries: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let r = format!("{rel}/{}", e.file_name().to_string_lossy());
            match e.file_type() {
                Ok(t) if t.is_dir() => walk(&e.path(), &r, depth + 1, files),
                Ok(t) if t.is_file() && wanted(&r) => files.push((r, e.path())),
                _ => {}
            }
        }
    }
    let mut out = Loaded::default();
    let mut files = Vec::new();
    walk(&src.path.join("vehicles"), "vehicles", 0, &mut files);
    for (rel, path) in files {
        match std::fs::read(&path) {
            Ok(b) => ingest(&mut out, idx, &src.label, &rel, &b),
            Err(e) => out.problems.push(format!("{}: {rel}: {e}", src.label)),
        }
    }
    out
}

pub fn sources(paths: &Paths) -> Vec<Source> {
    let mut out = Vec::new();
    let mut add_zips = |dir: PathBuf, is_mod: bool| {
        let mut v: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        v.sort();
        for p in v {
            let label = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let zip = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
            // Never index our own output, or parts would multiply on each build.
            if zip && !label.eq_ignore_ascii_case(writer::MOD_DIR) {
                out.push(Source { label, path: p, is_mod });
            }
        }
    };
    if let Some(g) = &paths.game {
        add_zips(g.join("content").join("vehicles"), false);
    }
    if let Some(u) = &paths.user {
        add_zips(u.join("mods"), true);
        add_zips(u.join("mods").join("repo"), true);
        let mut v: Vec<_> =
            std::fs::read_dir(u.join("mods").join("unpacked")).into_iter().flatten().flatten().map(|e| e.path()).collect();
        v.sort();
        for p in v {
            let label = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if p.is_dir() && !label.eq_ignore_ascii_case(writer::MOD_DIR) {
                out.push(Source { label, path: p, is_mod: true });
            }
        }
    }
    out
}

pub fn scan(paths: &Paths, progress: impl Fn(usize, usize) + Sync) -> Catalog {
    scan_sources(sources(paths), progress)
}

pub fn scan_sources(sources: Vec<Source>, progress: impl Fn(usize, usize) + Sync) -> Catalog {
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let results = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).min(8);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(src) = sources.get(i) else { break };
                let l = if src.path.is_dir() { load_dir(i, src) } else { load_zip(i, src) };
                results.lock().unwrap().push((i, l));
                progress(done.fetch_add(1, Ordering::Relaxed) + 1, sources.len());
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    // Source order decides overrides: later mods replace same-named parts.
    results.sort_by_key(|r| r.0);
    let mut cat = Catalog { sources, ..Default::default() };
    let mut default_pc = BTreeMap::new();
    let mut configs = BTreeMap::new();
    for (_, l) in results {
        default_pc.extend(l.default_pc);
        configs.extend(l.configs);
        cat.problems.extend(l.problems);
        cat.vehicles.extend(l.vehicles);
        for p in l.parts {
            let key = (p.namespace.clone(), p.name.clone());
            if let Some(&i) = cat.index.get(&key) {
                cat.parts[i] = p;
            } else {
                cat.index.insert(key, cat.parts.len());
                cat.parts.push(p);
            }
        }
    }
    for ((ns, name), c) in configs {
        let is_default = default_pc.get(&ns) == Some(&name);
        // Without a named default, the first configuration will do.
        if is_default || !cat.configs.contains_key(&ns) {
            cat.configs.insert(ns, c);
        }
    }
    let specs: Vec<(String, String)> = cat.parts.iter().map(|p| physics::spec(&cat, p)).collect();
    cat.parts.iter_mut().zip(specs).for_each(|(p, s)| (p.spec, p.spec_us) = s);
    cat
}

impl Catalog {
    /// Look a part up the way a car sees it: its own folder, then `common`.
    pub fn find(&self, namespace: &str, name: &str) -> Option<&Part> {
        [namespace, "common"].iter().find_map(|ns| {
            self.index.get(&(ns.to_string(), name.to_string())).map(|&i| &self.parts[i])
        })
    }
    pub fn vehicle_name<'a>(&'a self, ns: &'a str) -> &'a str {
        if ns == "common" {
            return "Shared (common)";
        }
        self.vehicles.get(ns).map_or(ns, |s| s.as_str())
    }
}

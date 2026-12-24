//! Writes everything as one unpacked mod. Only files listed in our own
//! manifest are ever replaced or deleted.
use crate::{fleet::CarBuild, jbeam};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::io;
use std::path::{Component, Path, PathBuf};

pub const MOD_DIR: &str = "engineng";
const MANIFEST: &str = "engineng_manifest.json";
const LUA_EXT: &str = include_str!("../../../mod/lua/ge/extensions/engineng.lua");
const LUA_BOOT: &str = include_str!("../../../mod/scripts/engineng/modScript.lua");

pub fn mod_path(user: &Path) -> PathBuf {
    user.join("mods").join("unpacked").join(MOD_DIR)
}

pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

fn manifest(root: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(root.join(MANIFEST)).unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or_default();
    v["files"].as_array().into_iter().flatten().filter_map(Value::as_str)
        // A tampered manifest must not reach outside the mod folder.
        .filter(|s| Path::new(s).components().all(|c| matches!(c, Component::Normal(_))))
        .map(String::from).collect()
}

/// Write the mod: parts, ready-made configurations and the in-game script.
pub fn build(user: &Path, cars: &[CarBuild]) -> io::Result<()> {
    if !user.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "the BeamNG user folder does not exist"));
    }
    let root = mod_path(user);
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    let mut by_ns: BTreeMap<&str, Map<String, Value>> = BTreeMap::new();
    for c in cars {
        if !crate::scan::safe_name(&c.namespace) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("bad vehicle folder name: {}", c.namespace)));
        }
        by_ns.entry(&c.namespace).or_default().extend(c.parts.clone());
        let base = format!("vehicles/{}", c.namespace);
        files.insert(format!("{base}/engineng_{}.pc", c.design), jbeam::to_string(&c.config));
        files.insert(
            format!("{base}/info_engineng_{}.json", c.design),
            jbeam::to_string(&json!({ "Configuration": c.title, "Config Type": "Custom", "Description": "Made with EngineNG" })),
        );
    }
    for (ns, parts) in by_ns {
        files.insert(parts_file(ns), jbeam::to_string(&Value::Object(parts)));
    }
    files.insert("lua/ge/extensions/engineng.lua".into(), LUA_EXT.into());
    files.insert("scripts/engineng/modScript.lua".into(), LUA_BOOT.into());

    let old = manifest(&root);
    // Record old and new first, so an interrupted build can still be cleaned.
    let mut all: Vec<&String> = files.keys().chain(old.iter()).collect();
    all.sort();
    all.dedup();
    write_atomic(&root.join(MANIFEST), json!({ "files": all }).to_string().as_bytes())?;
    for (rel, text) in &files {
        write_atomic(&root.join(rel), text.as_bytes())?;
    }
    for rel in old.iter().filter(|r| !files.contains_key(*r)) {
        match std::fs::remove_file(root.join(rel)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    write_atomic(&root.join(MANIFEST), json!({ "files": files.keys().collect::<Vec<_>>() }).to_string().as_bytes())?;
    Ok(())
}

fn parts_file(ns: &str) -> String {
    format!("vehicles/{ns}/engineng/engineng_parts.jbeam")
}

/// Ask the in-game extension to fit a design to whatever car is being driven.
pub fn request_apply(user: &Path, id: u64, cars: &[CarBuild]) -> io::Result<()> {
    let mut map = Map::new();
    for c in cars {
        let slots: Vec<Value> = c.picks.iter().map(|(s, p)| json!({ "slot": s, "part": p })).collect();
        map.insert(c.namespace.clone(), json!({ "slots": slots, "files": [format!("/{}", parts_file(&c.namespace))] }));
    }
    let title = cars.first().map_or("", |c| &c.title);
    write_atomic(&user.join("engineng").join("apply.json"), json!({ "id": id, "title": title, "cars": map }).to_string().as_bytes())
}

/// The game's answer to request `id`, once there is one.
pub fn apply_status(user: &Path, id: u64) -> Option<(bool, String)> {
    let t = std::fs::read_to_string(user.join("engineng").join("status.json")).ok()?;
    let v: Value = serde_json::from_str(&t).ok()?;
    (v["id"].as_u64()? == id).then(|| (v["ok"] == true, v["message"].as_str().unwrap_or("").to_string()))
}

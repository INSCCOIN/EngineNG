//! Finding the game and the user folder.
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Paths {
    /// Folder that contains `content/vehicles`.
    pub game: Option<PathBuf>,
    /// Folder that contains `mods`.
    pub user: Option<PathBuf>,
}

pub fn is_game_dir(p: &Path) -> bool {
    p.join("content").join("vehicles").is_dir()
}

/// Steam libraries listed in libraryfolders.vdf.
pub fn steam_libraries(vdf: &str) -> Vec<PathBuf> {
    vdf.lines()
        .filter_map(|l| {
            let q: Vec<&str> = l.split('"').collect();
            (q.len() >= 4 && q[1] == "path").then(|| PathBuf::from(q[3].replace("\\\\", "\\")))
        })
        .collect()
}

pub fn detect() -> Paths {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let mut steam = vec![
        PathBuf::from(r"C:\Program Files (x86)\Steam"),
        PathBuf::from(r"C:\Program Files\Steam"),
    ];
    for d in 'D'..='H' {
        steam.push(PathBuf::from(format!(r"{d}:\SteamLibrary")));
        steam.push(PathBuf::from(format!(r"{d}:\Steam")));
    }
    if let Some(h) = env("HOME") {
        steam.push(h.join(".local/share/Steam"));
    }
    let extra: Vec<PathBuf> = steam
        .iter()
        .filter_map(|s| std::fs::read_to_string(s.join("steamapps/libraryfolders.vdf")).ok())
        .flat_map(|t| steam_libraries(&t))
        .collect();
    steam.extend(extra);
    let game = steam
        .iter()
        .map(|s| s.join("steamapps").join("common").join("BeamNG.drive"))
        .find(|p| is_game_dir(p));

    let mut roots = Vec::new();
    if let Some(l) = env("LOCALAPPDATA") {
        roots.push(l.join("BeamNG").join("BeamNG.drive"));
        roots.push(l.join("BeamNG.drive"));
    }
    if let Some(h) = env("HOME") {
        roots.push(h.join(".local/share/BeamNG/BeamNG.drive"));
    }
    Paths { game, user: roots.iter().find_map(|r| user_dir_in(r)) }
}

/// Newer versions use `current`; older ones a folder per version (`0.35`).
fn user_dir_in(root: &Path) -> Option<PathBuf> {
    let cur = root.join("current");
    if cur.is_dir() {
        return Some(cur);
    }
    let mut v: Vec<(u32, PathBuf)> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().into_string().ok()?;
            let minor = n.strip_prefix("0.")?.parse().ok()?;
            Some((minor, e.path()))
        })
        .collect();
    v.sort();
    v.pop().map(|x| x.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vdf() {
        let v = steam_libraries("\"0\"\n{\n\t\"path\"\t\t\"D:\\\\Games\"\n\t\"label\" \"\"\n}");
        assert_eq!(v, [PathBuf::from("D:\\Games")]);
    }
}

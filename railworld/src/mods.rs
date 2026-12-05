//! The mod jars in a folder, each with a hash, so that a copy elsewhere can be kept the same by sending only what
//! differs. The hash is FNV-1a over the file's bytes: no protection against anyone, only a check of sameness.

use serde::Serialize;
use std::path::Path;

#[derive(Serialize)]
pub struct Mod {
    pub name: String,
    pub size: u64,
    pub hash: String,
}

pub fn fnv1a(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// The jars in `dir`, by name; none where there is no such folder.
pub fn list(dir: &Path) -> Vec<Mod> {
    let mut mods: Vec<Mod> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".jar"))
        .filter_map(|e| {
            let bytes = std::fs::read(e.path()).ok()?;
            Some(Mod { name: e.file_name().to_string_lossy().into(), size: bytes.len() as u64, hash: fnv1a(&bytes) })
        })
        .collect();
    mods.sort_by(|a, b| a.name.cmp(&b.name));
    mods
}

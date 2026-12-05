//! The earthworks in strips: the planned works split by region columns, each strip built by a server of its own on a
//! copy of the world, its regions then taken back into the world. Minecraft generates a world's chunks on few
//! threads, so several servers side by side generate (and build) several times as fast.
//!
//! A strip's server only keeps what lies in its own region columns. What the works do beyond (a tree felled over the
//! seam, water walled off next to a cutting) is lost there, so the main server builds the works near each seam once
//! more afterwards; the works are made to be built twice (a fill or a cut to the same height is no change).

use serde::Deserialize;
use serde_json::value::RawValue;
use std::collections::BTreeMap;
use std::path::Path;

/// The file railgen writes, as the strips' files are named after it.
pub const WORKS: &str = "rail_works.json";
/// The works near the seams, built by the main server after the strips.
pub const SEAMS: &str = "rail_works_seams.json";
/// Blocks on each side of a seam whose works are built once more.
const SEAM_REACH: i32 = 32;
/// Most servers at a time: past this the disk and the memory are the limit, not the generator.
const MOST: usize = 8;

#[derive(Deserialize)]
struct Works<'a> {
    format: String,
    #[serde(default)]
    version: Option<u32>,
    palette: Vec<String>,
    #[serde(borrow)]
    ops: Vec<&'a RawValue>,
}

/// One strip: its works file in the world folder and the region columns it keeps (both ends included).
pub struct Strip {
    pub file: String,
    pub from: i32,
    pub to: i32,
    pub ops: usize,
}

/// How many strips this machine builds at once: a server for every four cores, fewer with several jobs at a time.
/// RAILWORLD_STRIPS sets it outright (1 builds the works in one piece).
pub fn count(parallel: usize) -> usize {
    if let Some(n) = std::env::var("RAILWORLD_STRIPS").ok().and_then(|v| v.parse::<usize>().ok()) {
        return n.clamp(1, MOST);
    }
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    (cores / 4 / parallel.max(1)).clamp(1, MOST)
}

/// The block x of an operation: `["f",x,z,...]`.
fn x_of(op: &RawValue) -> Option<i32> {
    op.get().split(',').nth(1)?.trim().parse().ok()
}

/// Splits the world's works into up to `n` strips of about as many operations each, written beside them, and the
/// works near their seams. None where one piece is all there is (fewer than two region columns, or `n` is 1).
pub fn split(world: &Path, n: usize) -> Result<Option<Vec<Strip>>, String> {
    if n < 2 {
        return Ok(None);
    }
    let text = std::fs::read_to_string(world.join(WORKS)).map_err(|e| format!("{WORKS}: {e}"))?;
    let works: Works = serde_json::from_str(&text).map_err(|e| format!("{WORKS}: {e}"))?;
    let mut columns: BTreeMap<i32, usize> = BTreeMap::new();
    for op in &works.ops {
        let x = x_of(op).ok_or(format!("{WORKS}: an operation without x: {}", op.get()))?;
        *columns.entry(x >> 9).or_default() += 1;
    }
    let n = n.min(columns.len());
    if n < 2 {
        return Ok(None);
    }
    // Contiguous columns, cut where the running count passes the next n-th of all.
    let total = works.ops.len();
    let mut ends = Vec::new();
    let mut sum = 0;
    let keys: Vec<i32> = columns.keys().copied().collect();
    for (i, column) in keys.iter().enumerate() {
        sum += columns[column];
        let left = keys.len() - i - 1;
        let still = n - 1 - ends.len();
        if still > 0 && (sum * n >= total * (ends.len() + 1) || left == still) {
            ends.push(*column);
        }
    }
    // The outer strips reach to the world's ends, so every region belongs to one.
    let mut strips = Vec::new();
    let mut from = i32::MIN;
    for (k, end) in ends.iter().chain(std::iter::once(&i32::MAX)).enumerate() {
        strips.push(Strip { file: format!("rail_works_strip{k}.json"), from, to: *end, ops: 0 });
        from = end.saturating_add(1);
    }
    let seams: Vec<i32> = ends.iter().map(|end| (end + 1) * 512).collect();
    let mut parts: Vec<Vec<&str>> = vec![Vec::new(); strips.len()];
    let mut near = Vec::new();
    for op in &works.ops {
        let x = x_of(op).unwrap();
        let k = strips.iter().position(|s| (s.from..=s.to).contains(&(x >> 9))).unwrap();
        parts[k].push(op.get());
        if seams.iter().any(|seam| (x - seam).abs() <= SEAM_REACH) {
            near.push(op.get());
        }
    }
    let head = format!(
        "{{\"format\":{},\"version\":{},\"palette\":{},\"ops\":[",
        serde_json::to_string(&works.format).unwrap(),
        works.version.unwrap_or(1),
        serde_json::to_string(&works.palette).unwrap()
    );
    let write = |name: &str, ops: &[&str]| {
        std::fs::write(world.join(name), format!("{head}{}]}}", ops.join(","))).map_err(|e| format!("{name}: {e}"))
    };
    for (strip, ops) in strips.iter_mut().zip(&parts) {
        strip.ops = ops.len();
        write(&strip.file, ops)?;
    }
    write(SEAMS, &near)?;
    Ok(Some(strips))
}

/// The world copied for a strip's server, without the lock of the server that left it.
pub fn copy_world(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?.flatten() {
        let target = to.join(entry.file_name());
        if entry.file_name() == "session.lock" {
            continue;
        }
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            copy_world(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target).map_err(|e| format!("{}: {e}", target.display()))?;
        }
    }
    Ok(())
}

/// Takes a strip's regions (blocks, entities, points of interest) from its server's world into the main one.
pub fn take_back(strip: &Strip, from: &Path, world: &Path) -> Result<usize, String> {
    let mut taken = 0;
    for folder in ["region", "entities", "poi"] {
        let Ok(entries) = std::fs::read_dir(from.join(folder)) else { continue };
        std::fs::create_dir_all(world.join(folder)).map_err(|e| e.to_string())?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            // r.<x>.<z>.mca
            let Some(x) = name.split('.').nth(1).and_then(|x| x.parse::<i32>().ok()) else { continue };
            if name.ends_with(".mca") && (strip.from..=strip.to).contains(&x) {
                std::fs::copy(entry.path(), world.join(folder).join(&name)).map_err(|e| format!("{name}: {e}"))?;
                taken += 1;
            }
        }
    }
    Ok(taken)
}

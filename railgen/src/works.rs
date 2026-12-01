//! What is built for the tracks to lie on: embankments, cuttings, bridges, tunnels. Written to
//! `rail_works.json` as operations on single columns, which `/cor works` carries out in the
//! game. Fills and cuts name only a height: the game knows the real ground, the plan only the
//! surveyed one, so "fill up to here" and "nothing above here" fit whatever is there.

use crate::geom::{block, tangents, V2};
use crate::line::{Kind, Profile};
use crate::net::TRACK_SPACING;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

pub const FILE_NAME: &str = "rail_works.json";

/// How far from a line's middle its level bed reaches: two tracks and a shoulder.
pub const BED: f64 = TRACK_SPACING / 2.0 + 3.1;
/// Blocks an embankment runs out for each block it falls.
const FILL_SLOPE: f64 = 1.5;
/// Deepest a fill reaches for ground; under that it is no embankment.
const FILL_DEPTH: i32 = 64;
/// Bridge piers go down as far as there is no ground.
const PIER_DEPTH: i32 = 600;
/// Blocks from one bridge pier to the next, the pier included.
const BAY: usize = 24;
const PIER: usize = 4;
/// Height over the ground from which a bridge stands on arches.
const ARCH_HEIGHT: f64 = 10.0;

pub const STONE: &str = "minecraft:stone";
pub const GRAVEL: &str = "minecraft:gravel";
pub const DIRT: &str = "minecraft:dirt";
pub const GRASS: &str = "minecraft:grass_block";
pub const AIR: &str = "minecraft:air";
const MASONRY: &str = "minecraft:stone_bricks";
const PARAPET: &str = "minecraft:stone_brick_wall";
const DECK: &str = "minecraft:smooth_stone";
const GIRDER: &str = "minecraft:polished_andesite";
const LIGHT: &str = "minecraft:sea_lantern";

enum Op {
    /// Fills from `top` down to the ground with `block`, the top one `cap`.
    Fill { x: i32, z: i32, top: i32, block: usize, cap: usize, depth: i32 },
    /// Clears everything from `floor` up; the ground left under it gets `cap`.
    Cut { x: i32, z: i32, floor: i32, cap: Option<usize> },
    /// Sets `y0..=y1` to `block`, whatever is there.
    Set { x: i32, z: i32, y0: i32, y1: i32, block: usize },
}

#[derive(Default)]
pub struct Works {
    palette: Vec<String>,
    index: HashMap<String, usize>,
    ops: Vec<Op>,
}

impl Works {
    fn block(&mut self, name: &str) -> usize {
        if let Some(&i) = self.index.get(name) {
            return i;
        }
        self.palette.push(name.to_string());
        self.index.insert(name.to_string(), self.palette.len() - 1);
        self.palette.len() - 1
    }

    pub fn fill(&mut self, x: i32, z: i32, top: i32, block: &str, cap: &str, depth: i32) {
        let (block, cap) = (self.block(block), self.block(cap));
        self.ops.push(Op::Fill { x, z, top, block, cap, depth });
    }

    pub fn cut(&mut self, x: i32, z: i32, floor: i32, cap: Option<&str>) {
        let cap = cap.map(|c| self.block(c));
        self.ops.push(Op::Cut { x, z, floor, cap });
    }

    pub fn set(&mut self, x: i32, z: i32, y0: i32, y1: i32, block: &str) {
        if y0 <= y1 {
            let block = self.block(block);
            self.ops.push(Op::Set { x, z, y0, y1, block });
        }
    }

    /// A level bed of ballast at `rail`'s foot, with nothing above it.
    pub fn bed(&mut self, x: i32, z: i32, rail: i32) {
        self.fill(x, z, rail - 2, STONE, STONE, FILL_DEPTH);
        // Ballast on top wherever the bed lies, on ground that was already that high too.
        self.set(x, z, rail - 1, rail - 1, GRAVEL);
        self.cut(x, z, rail, None);
    }

    /// The slope `out` blocks beside a bed at `rail`: an embankment where the ground is lower,
    /// the side of a cutting where it is higher.
    pub fn slope(&mut self, x: i32, z: i32, rail: i32, out: f64) {
        self.fill(x, z, rail - 1 - (out / FILL_SLOPE).ceil() as i32, DIRT, GRASS, FILL_DEPTH);
        self.cut(x, z, rail + out.floor() as i32, Some(GRASS));
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn write(&self, dir: &Path) -> std::io::Result<()> {
        let mut out = String::with_capacity(self.ops.len() * 24 + 256);
        out.push_str("{\"format\":\"cor-rail-works\",\"version\":1,\"palette\":");
        out.push_str(&serde_json::to_string(&self.palette).map_err(std::io::Error::other)?);
        out.push_str(",\"ops\":[");
        for (i, op) in self.ops.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = match *op {
                Op::Fill { x, z, top, block, cap, depth } => write!(out, "[\"f\",{x},{z},{top},{block},{cap},{depth}]"),
                Op::Cut { x, z, floor, cap } => write!(out, "[\"c\",{x},{z},{floor},{}]", cap.map_or(-1, |c| c as i64)),
                Op::Set { x, z, y0, y1, block } => write!(out, "[\"s\",{x},{z},{y0},{y1},{block}]"),
            };
        }
        out.push_str("]}");
        std::fs::write(dir.join(FILE_NAME), out)
    }
}

/// Everything a double-track line along `pts` (a block apart) with heights `prof` stands on.
pub fn line(w: &mut Works, pts: &[V2], prof: &Profile) {
    let n = pts.len();
    let tan = tangents(pts);
    let runs = prof.runs();
    let mut run_of = vec![0usize; n];
    for (r, &(a, b, _)) in runs.iter().enumerate() {
        run_of[a..=b].fill(r);
    }
    // How far out the earthworks of each point reach: as far as its slopes run.
    let depth: Vec<f64> = (0..n).map(|i| (prof.y[i] - prof.ground[i]).abs()).collect();
    let reach: Vec<f64> = (0..n)
        .map(|i| match prof.kind[i] {
            Kind::Open => {
                let near = depth[i.saturating_sub(8)..(i + 9).min(n)].iter().fold(0.0, |a: f64, &b| a.max(b));
                BED + 4.0 + FILL_SLOPE * near
            }
            Kind::Bridge => BED,
            Kind::Tunnel => BED + 3.0,
        })
        .collect();

    // Each column belongs to the point of the line it lies nearest beside.
    let mut columns: HashMap<(i32, i32), (f64, usize)> = HashMap::new();
    for i in 0..n {
        let across = tan[i].right();
        // Tracks at half blocks land a half up (geom::block), so the line's middle does too.
        let mid = pts[i].add(V2::new(0.5, 0.5));
        let mut v = -reach[i];
        while v <= reach[i] {
            let q = mid.add(across.scale(v));
            let (x, z) = (block(q.x), block(q.z));
            let exact = V2::new(x as f64, z as f64).sub(mid).dot(across).abs();
            let entry = columns.entry((x, z)).or_insert((f64::MAX, i));
            if exact < entry.0 {
                *entry = (exact, i);
            }
            v += 0.5;
        }
    }
    let mut sorted: Vec<((i32, i32), (f64, usize))> = columns.into_iter().collect();
    sorted.sort_by_key(|&(c, _)| c);

    for ((x, z), (off, i)) in sorted {
        // The block the rail lies in. Laid track keeps to whole heights at its anchors, up to
        // half a block off the plan: on level track both round alike, on a ramp the bed stays
        // under the lowest the track can lie, and the importer ballasts up to it.
        let level = (prof.y[(i + 8).min(n - 1)] - prof.y[i.saturating_sub(8)]).abs() < 0.05;
        let rail = if level { prof.y[i].round() } else { (prof.y[i] - 0.5).floor() } as i32;
        let (first, last, _) = runs[run_of[i]];
        match prof.kind[i] {
            Kind::Open => {
                if off <= BED {
                    w.bed(x, z, rail);
                } else {
                    w.slope(x, z, rail, off - BED);
                }
            }
            Kind::Bridge => {
                if off > BED {
                    continue;
                }
                w.cut(x, z, rail, None);
                w.set(x, z, rail - 1, rail - 1, DECK);
                // The parapet on the deck's outermost block, clear of the trains.
                if off > BED - 0.6 {
                    w.set(x, z, rail, rail, PARAPET);
                    continue;
                }
                let high = depth[first..=last].iter().fold(0.0, |a: f64, &b| a.max(b)) >= ARCH_HEIGHT;
                let (from_start, to_end) = (i - first, last - i);
                let bay = from_start % BAY;
                if from_start < PIER || to_end < PIER || bay < PIER {
                    w.fill(x, z, rail - 2, MASONRY, MASONRY, PIER_DEPTH);
                } else if high {
                    // A round arch between the piers, the masonry above it solid up to the deck.
                    let radius = (BAY - PIER) as f64 / 2.0;
                    let from_crown = (bay - PIER) as f64 + 0.5 - radius;
                    let rise = (radius * radius - from_crown * from_crown).max(0.0).sqrt();
                    w.set(x, z, rail - 2 - (radius - rise).floor() as i32, rail - 2, MASONRY);
                } else {
                    w.set(x, z, rail - 2, rail - 2, GIRDER);
                }
            }
            Kind::Tunnel => {
                let mouth = i - first < 2 || last - i < 2;
                if off <= BED {
                    // The bore's roof is lower toward its sides.
                    let room = if off <= BED - 3.0 { 8 } else if off <= BED - 1.0 { 7 } else { 6 };
                    w.set(x, z, rail - 2, rail - 2, STONE);
                    w.set(x, z, rail - 1, rail - 1, GRAVEL);
                    w.set(x, z, rail, rail + room - 1, AIR);
                    w.set(x, z, rail + room, if mouth { rail + 9 } else { rail + room }, MASONRY);
                } else if off <= BED + 1.0 {
                    w.set(x, z, rail - 1, if mouth { rail + 9 } else { rail + 7 }, MASONRY);
                    if i % 12 == 0 && !mouth {
                        w.set(x, z, rail + 3, rail + 3, LIGHT);
                    }
                } else if mouth {
                    w.set(x, z, rail - 1, rail + 9, MASONRY);
                }
            }
        }
    }
}

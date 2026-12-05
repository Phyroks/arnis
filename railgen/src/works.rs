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
/// The same for a single track.
pub const BED_SINGLE: f64 = 3.1;
/// How far from a track's middle its ballast reaches where it has a bed of its own: between two
/// tracks six apart it meets the other's.
const BALLAST: f64 = 3.1;
/// Blocks an embankment runs out for each block it falls, at most and at least: slopes are
/// steeper in one place and flatter in the next, as soil lies.
const FILL_SLOPE: f64 = 2.0;
const FILL_SLOPE_MIN: f64 = 1.2;
/// The same for the sides of a cutting.
const CUT_SLOPE: (f64, f64) = (0.8, 1.4);
/// How far beside the bed the earthworks reach for each block the line lies above or below the
/// ground, and at most.
const REACH_PER_DEPTH: f64 = 3.0;
const REACH_MAX: f64 = 72.0;
/// How many points into a tunnel the hill over it is graded back from the portal, and how much
/// further out to the sides that slope reaches for each point nearer the mouth.
const PORTAL_GRADE: usize = 24;
const PORTAL_SPREAD: f64 = 1.5;
/// Over how many blocks a slope changes its steepness.
const SLOPE_GRAIN: f64 = 14.0;
/// Deepest a fill reaches for ground; under that it is no embankment.
const FILL_DEPTH: i32 = 64;
/// Bridge piers go down as far as there is no ground.
const PIER_DEPTH: i32 = 600;
/// Length of a bridge pier along the line.
const PIER: usize = 4;
/// Height over the ground from which a bridge stands on stone arches, and from which on wide
/// concrete ones.
const ARCH_HEIGHT: f64 = 10.0;
const HIGH_ARCH_HEIGHT: f64 = 20.0;
/// Blocks of water from which a bridge is a row of trusses.
const WIDE_WATER: usize = 120;
/// Shortest bridge whose deck hangs from an arch, and the longest that crosses a dry valley so.
const TIED: (usize, usize) = (40, 80);
/// How much wider an arch bridge's deck is to either side than the bed: its arches stand outside the masts.
const TIED_OUT: f64 = 2.0;
/// The walkway beside a line's bed, level with its ballast, before the shoulder falls away: signals and boards
/// stand on it.
const WALK: f64 = 1.0;
/// Length and height of one field of a truss; trains pass under its top.
const PANEL: usize = 8;
/// How far inside the bed's edge parapets, trusses and arches stand, clear of the trains.
const EDGE_IN: f64 = 0.3;

pub const STONE: &str = "minecraft:stone";
pub const GRAVEL: &str = "minecraft:gravel";
pub const DIRT: &str = "minecraft:dirt";
pub const AIR: &str = "minecraft:air";
/// In place of a block on top of a fill or under a cut: whatever covers the ground there
/// (grass, sand, snow, stone), so earthworks look like the land they lie in.
pub const NATURAL: &str = "natural";
const NATURAL_INDEX: usize = usize::MAX;

/// Smooth noise from 0 to 1 that changes over about `grain` blocks.
fn noise(x: i32, z: i32, grain: f64) -> f64 {
    let corner = |ix: i64, iz: i64| {
        let mut h = (ix as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (iz as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
        h ^= h >> 29;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 32;
        (h % 1024) as f64 / 1023.0
    };
    let (fx, fz) = (x as f64 / grain, z as f64 / grain);
    let (ix, iz) = (fx.floor() as i64, fz.floor() as i64);
    let ease = |t: f64| t * t * (3.0 - 2.0 * t);
    let (tx, tz) = (ease(fx - ix as f64), ease(fz - iz as f64));
    let top = corner(ix, iz) * (1.0 - tx) + corner(ix + 1, iz) * tx;
    let bottom = corner(ix, iz + 1) * (1.0 - tx) + corner(ix + 1, iz + 1) * tx;
    top * (1.0 - tz) + bottom * tz
}
const MASONRY: &str = "minecraft:stone_bricks";
const PARAPET: &str = "minecraft:stone_brick_wall";
const DECK: &str = "minecraft:smooth_stone";
const GIRDER: &str = "minecraft:polished_andesite";
const LIGHT: &str = "minecraft:sea_lantern";
const CONCRETE: &str = "minecraft:white_concrete";
const RAILING: &str = "minecraft:iron_bars";
const STEEL: &str = "minecraft:polished_deepslate";
const STEEL_POST: &str = "minecraft:polished_deepslate_wall";
const STEEL_STEP: &str = "minecraft:polished_deepslate_stairs";
/// The cap of a pier under a beam's bearings, and the course of dressed stone along a viaduct's deck.
const PIER_CAP: &str = "minecraft:smooth_stone";
const CORNICE: &str = "minecraft:stone_brick_slab[type=top]";
const PILLAR_CAP: &str = "minecraft:stone_brick_slab";
/// How far inside the deck's edge a concrete viaduct's box girder and its piers end: the deck reaches out over them.
const BOX_IN: f64 = 1.5;
const BOX_PIER_IN: f64 = 2.5;
const HANGER: &str = "minecraft:chain";

const ARCH_RING: &str = "minecraft:polished_andesite";
const TUBE: &str ="minecraft:light_gray_concrete";
const PORTAL_STONE: &str = "minecraft:smooth_sandstone";
const WALKWAY: &str = "minecraft:smooth_stone";
/// Slab track (Feste Fahrbahn) of a high-speed line: concrete over its whole bed, under the
/// sleepers, between the tracks and out to the walkways and shoulders, in its stations too.
const SLAB_TRACK: &str = "minecraft:smooth_stone";
/// Length from which a tunnel is a concrete tube.
const CONCRETE_TUNNEL: usize = 300;

/// Clear height of a tunnel `off` from its middle, its bed `bed` either side: upright walls five
/// blocks high, over them a round vault a little wider than the bed (eleven blocks high at its
/// crown over two tracks, nine over one). Even over the walkway it leaves eight blocks: the masts
/// of the overhead line stand there, their cantilevers seven blocks over the rail.
fn vault(off: f64, bed: f64) -> i32 {
    let radius = bed + 1.0;
    5 + ((radius * radius - off * off).max(0.0).sqrt() + 0.5).floor() as i32
}

/// Noise barriers: how far beyond the bed they stand, their height
/// over the rail, the blocks from post to post, and how deep a cutting needs none.
const BARRIER_OUT: f64 = 1.2;
const BARRIER_HEIGHT: i32 = 4;
const BARRIER_BAY: usize = 5;
const BARRIER_CUTTING: f64 = 3.0;
const BARRIER_FOOT: &str = "minecraft:light_gray_concrete";
const BARRIER_PANEL: &str = "minecraft:green_terracotta";
const BARRIER_BAND: &str = "minecraft:lime_terracotta";
const BARRIER_POST: &str = "minecraft:gray_concrete";
/// How far beside the bed its ballast falls away a block: the shoulder of the bed, and in a cutting its ditch.
const SHOULDER: f64 = 1.2;
/// Widest strip between two station tracks that is ballast like them.
const BETWEEN: i32 = 8;
const BARRIER_GLASS: &str = "minecraft:light_gray_stained_glass";

/// What a bridge looks like, after what it crosses.
#[derive(Clone, Copy, PartialEq)]
enum Design {
    /// Beams on stone piers: low, over dry ground or a brook.
    Girder,
    /// Round stone arches: a viaduct.
    Stone,
    /// Wide flat concrete arches on tall piers.
    Concrete,
    /// Steel trusses on stone piers, over wide water.
    Truss,
    /// One concrete span hung from an arch on either side.
    Tied,
}

impl Design {
    /// For a bridge `len` long, at most `height` over the ground, with `wet` blocks of water.
    fn of(len: usize, height: f64, wet: usize) -> Self {
        // Over water the deck hangs from arches, span after span; only the widest waters get trusses. A dry valley
        // of a fitting width is crossed that way as well, every other one.
        // A high valley gets its viaduct of concrete, water in it or not.
        if wet >= WIDE_WATER {
            Design::Truss
        } else if height >= HIGH_ARCH_HEIGHT {
            Design::Concrete
        } else if len >= TIED.0 && (wet > 0 || (len <= TIED.1 && len % 2 == 0)) {
            Design::Tied
        } else if height >= ARCH_HEIGHT {
            Design::Stone
        } else {
            Design::Girder
        }
    }

    /// Blocks from one pier to the next, about.
    fn bay(self) -> usize {
        match self {
            Design::Girder => 16,
            Design::Stone => 14,
            Design::Concrete => 32,
            Design::Truss => 32,
            Design::Tied => 56,
        }
    }

    /// How far from the middle the deck reaches, for a bed `bed` wide.
    fn width(self, bed: f64) -> f64 {
        if matches!(self, Design::Tied | Design::Truss) { bed + TIED_OUT } else { bed }
    }

    fn masonry(self) -> &'static str {
        if matches!(self, Design::Concrete | Design::Tied) { CONCRETE } else { MASONRY }
    }

    fn parapet(self) -> &'static str {
        if self == Design::Stone { PARAPET } else { RAILING }
    }

    /// Whether the deck reaches out over what carries it: piers narrower than the deck between the abutments.
    fn slender(self) -> bool {
        self != Design::Stone
    }

    /// A pier in one column `off` from the middle; `end` at the bridge's ends, where it is an abutment as wide as
    /// the deck.
    fn pier(self, w: &mut Works, x: i32, z: i32, rail: i32, off: f64, bed: f64, end: bool) {
        let block = self.masonry();
        match self {
            Design::Stone => w.fill(x, z, rail - 2, block, block, PIER_DEPTH),
            Design::Concrete | Design::Tied => {
                if end || off <= bed - BOX_PIER_IN {
                    w.fill(x, z, rail - 2, block, block, PIER_DEPTH);
                } else if off <= bed - BOX_IN {
                    // The box girder at its deepest, over the pier.
                    w.set(x, z, rail - 6, rail - 2, block);
                } else {
                    w.set(x, z, rail - 2, rail - 2, block);
                }
            }
            Design::Girder | Design::Truss => {
                let beam = if self == Design::Truss { STEEL } else { GIRDER };
                if off > bed - 1.0 {
                    // The main girders run on over the pier.
                    w.set(x, z, rail - 3, rail - 2, STEEL);
                    if end {
                        w.fill(x, z, rail - 4, block, block, PIER_DEPTH);
                    }
                } else {
                    w.fill(x, z, rail - 4, block, block, PIER_DEPTH);
                    w.set(x, z, rail - 3, rail - 3, PIER_CAP);
                    w.set(x, z, rail - 2, rail - 2, beam);
                }
            }
        }
    }

    /// What carries the deck in one column of a span, block `s` of `len`.
    fn span(self, w: &mut Works, x: i32, z: i32, rail: i32, s: usize, len: usize, off: f64, bed: f64) {
        match self {
            // Two plate girders under the deck's edges, cross girders between them.
            Design::Girder | Design::Truss => {
                let beam = if self == Design::Truss { STEEL } else { GIRDER };
                if off > bed - 1.0 {
                    w.set(x, z, rail - 3, rail - 2, STEEL);
                } else {
                    w.set(x, z, rail - 2 - i32::from(s % 4 == 0), rail - 2, beam);
                }
            }
            Design::Stone => {
                // Half circles, solid from the arch up to the deck, with a ring of dressed stone.
                let half = len as f64 / 2.0;
                let from_crown = s as f64 + 0.5 - half;
                let drop = half - (half * half - from_crown * from_crown).max(0.0).sqrt();
                let soffit = rail - 3 - drop.floor() as i32;
                w.set(x, z, soffit, rail - 2, MASONRY);
                w.set(x, z, soffit, soffit, ARCH_RING);
            }
            Design::Concrete => {
                // A box girder, deeper toward its piers, the deck reaching out over it either side.
                let t = (2.0 * (s as f64 + 0.5) / len as f64 - 1.0).abs();
                let depth = 2 + (3.0 * t * t).round() as i32;
                let low = if off <= bed - BOX_IN { rail - 1 - depth } else { rail - 2 };
                w.set(x, z, low, rail - 2, CONCRETE);
            }
            Design::Tied => w.set(x, z, rail - 3, rail - 2, CONCRETE),
        }
    }

    /// What stands on the deck's edge at one block of the bridge, clear of the trains: a
    /// parapet, a truss, an arch. `part` is the block's place in its span, none on a pier; `crown` the highest
    /// the rail lies in that span, from which a truss or an arch is measured: on a climbing track it stays level.
    #[allow(clippy::too_many_arguments)]
    fn edge(self, w: &mut Works, x: i32, z: i32, rail: i32, crown: i32, part: Option<(usize, usize)>, ahead: V2) {
        let Some((s, len)) = part.filter(|_| matches!(self, Design::Truss | Design::Tied)) else {
            w.mark(x, z, Col::Parapet);
            if self == Design::Stone && part.is_none() {
                // Over each pier the parapet has a pillar.
                w.set(x, z, rail, rail, MASONRY);
                return w.set(x, z, rail + 1, rail + 1, PILLAR_CAP);
            }
            return w.set(x, z, rail, rail, self.parapet());
        };
        let from_end = s.min(len - 1 - s);
        match self {
            Design::Truss => {
                let (top, field, t) = (crown + PANEL as i32, from_end / PANEL, (from_end % PANEL) as i32);
                w.set(x, z, rail - 1, rail - 1, STEEL);
                w.set(x, z, top, top, STEEL);
                // An overhead line mast may stand in place of a post, joined to the truss above.
                w.mark(x, z, if t == 0 { Col::TrussPost } else { Col::Wall });
                if t == 0 {
                    // Slender posts, and slender diagonals: a flight of steps each.
                    w.set(x, z, rail, top - 1, STEEL_POST);
                } else if t < PANEL as i32 {
                    // Diagonals rise in one field and fall in the next, mirrored about the
                    // span's middle; steps face the way they climb.
                    let rising = field % 2 == 0;
                    let web = if rising { t } else { PANEL as i32 - t };
                    let up = if rising == (2 * s < len) { ahead } else { ahead.scale(-1.0) };
                    let facing = match (up.x.abs() > up.z.abs(), up.x > 0.0, up.z > 0.0) {
                        (true, true, _) => "east",
                        (true, false, _) => "west",
                        (false, _, true) => "south",
                        (false, _, false) => "north",
                    };
                    let step = format!("{STEEL_STEP}[facing={facing}]");
                    w.set(x, z, crown + web - 1, crown + web - 1, &step);
                }
            }
            _ => {
                w.mark(x, z, Col::Wall);
                w.set(x, z, rail, rail, RAILING);
                let rise = (len as f64 / 5.0).clamp(6.0, 12.0);
                let arch = |s: usize| {
                    let t = (s as f64 + 0.5) / len as f64;
                    (rise * 4.0 * t * (1.0 - t)).round() as i32
                };
                // The arch reaches down to its neighbour toward the nearer end, so it has no gap.
                let outer = if from_end == 0 { 0 } else { arch(from_end - 1) + 1 };
                let (top, foot) = (arch(s), outer.min(arch(s)));
                w.set(x, z, if foot == 0 { rail } else { crown + foot }, crown + top, CONCRETE);
                if from_end % 4 == 2 {
                    w.set(x, z, rail + 1, crown + foot - 1, HANGER);
                }
            }
        }
    }
}

/// One bridge: its design, and for each block along it its place in a span and that span's
/// length, or none on a pier.
struct Bridge {
    design: Design,
    parts: Vec<Option<(usize, usize)>>,
}

impl Bridge {
    fn new(len: usize, height: f64, wet: usize) -> Self {
        let design = Design::of(len, height, wet);
        // Piers at both ends and evenly between.
        let spans = ((len.saturating_sub(PIER) as f64 / design.bay() as f64).round() as usize).max(1);
        let free = len.saturating_sub((spans + 1) * PIER);
        let mut parts = vec![None; len];
        let mut at = PIER;
        for k in 0..spans {
            let span = free / spans + usize::from(k < free % spans);
            for s in 0..span {
                parts[at + s] = Some((s, span));
            }
            at += span + PIER;
        }
        Self { design, parts }
    }
}

enum Op {
    /// Fills from `top` down to the ground with `block`, the top one `cap`.
    Fill { x: i32, z: i32, top: i32, block: usize, cap: usize, depth: i32 },
    /// Clears everything from `floor` up; the ground left under it gets `cap`.
    Cut { x: i32, z: i32, floor: i32, cap: Option<usize> },
    /// Sets `y0..=y1` to `block`, whatever is there.
    Set { x: i32, z: i32, y0: i32, y1: i32, block: usize },
}

/// What the works build in a column that an overhead line mast must know of, from the least to the
/// most in its way.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Col {
    /// A bridge's deck.
    Deck,
    /// A platform, of a carriage floor's height.
    Platform,
    /// The escape walkway along a tunnel's wall.
    Walkway,
    /// A bridge's parapet: a mast may take its place.
    Parapet,
    /// A post of a truss: a mast may take its place, joined to the truss above.
    TrussPost,
    /// The rest of a truss, a tunnel's wall, a noise barrier, a lamp post: no mast.
    Wall,
}

#[derive(Default)]
pub struct Works {
    palette: Vec<String>,
    index: HashMap<String, usize>,
    ops: Vec<Op>,
    /// What each column holds, for the overhead line: the most in a mast's way.
    cols: HashMap<(i32, i32), Col>,
    /// The rooms of tunnels, cleared after everything else: a tunnel crossing another must not wall
    /// up its room.
    rooms: Vec<Op>,
    /// The columns of station tracks' ballast, with the rail's height.
    ballasted: HashMap<(i32, i32), i32>,
    /// While set, station tracks lie on slab track, as a high-speed line's stations do.
    pub slab: bool,
    /// The columns of such stations' slab, kept when their tracks are ballasted again.
    slabbed: std::collections::HashSet<(i32, i32)>,
}

impl Works {
    /// Notes what a column holds, keeping the most in a mast's way.
    pub fn mark(&mut self, x: i32, z: i32, col: Col) {
        let entry = self.cols.entry((x, z)).or_insert(col);
        *entry = (*entry).max(col);
    }

    /// What each column holds, for the overhead line.
    pub fn columns(&self) -> &HashMap<(i32, i32), Col> {
        &self.cols
    }

    /// Sets `y0..=y1` to `block` after all other works: a tunnel's room.
    fn room(&mut self, x: i32, z: i32, y0: i32, y1: i32, block: &str) {
        if y0 <= y1 {
            let block = self.block(block);
            self.rooms.push(Op::Set { x, z, y0, y1, block });
        }
    }

    fn block(&mut self, name: &str) -> usize {
        if name == NATURAL {
            return NATURAL_INDEX;
        }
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
        let lie = noise(x, z, SLOPE_GRAIN);
        let fill = FILL_SLOPE_MIN + (FILL_SLOPE - FILL_SLOPE_MIN) * lie;
        let cut = CUT_SLOPE.0 + (CUT_SLOPE.1 - CUT_SLOPE.0) * lie;
        self.fill(x, z, rail - 1 - (out / fill).ceil() as i32, DIRT, NATURAL, FILL_DEPTH);
        self.cut(x, z, rail + (out / cut).floor() as i32, Some(NATURAL));
    }

    /// Ballast between station tracks that lie close beside each other, where grass would be left in strips and
    /// wedges: a station's tracks lie in one field of ballast.
    pub fn ballast_between(&mut self) {
        let mut more: Vec<(i32, i32, i32)> = Vec::new();
        for (&(x, z), &rail) in &self.ballasted {
            for (dx, dz) in [(1, 0), (0, 1)] {
                let at = |k: i32| self.ballasted.get(&(x + dx * k, z + dz * k));
                if at(1).is_some() {
                    continue;
                }
                if let Some(k) = (2..=BETWEEN + 1).find(|&k| at(k).is_some()).filter(|&k| at(k) == Some(&rail)) {
                    more.extend((1..k).map(|j| (x + dx * j, z + dz * j, rail)));
                }
            }
        }
        more.sort_unstable();
        more.dedup();
        for (x, z, rail) in more {
            self.ballasted.insert((x, z), rail);
            // Between tracks of slab track, slab track too: the nearest ballasted column tells.
            let slab = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dz)| self.slabbed.contains(&(x + dx, z + dz)));
            if slab {
                self.slabbed.insert((x, z));
            }
            self.set(x, z, rail - 2, rail - 2, STONE);
            self.set(x, z, rail - 1, rail - 1, if slab { SLAB_TRACK } else { GRAVEL });
        }
    }

    /// The column next to a bed: its ballast falls away a block there, on an embankment its shoulder, in a cutting
    /// the ditch along its foot.
    fn shoulder(&mut self, x: i32, z: i32, rail: i32, top: &str) {
        self.fill(x, z, rail - 2, STONE, top, FILL_DEPTH);
        self.cut(x, z, rail - 1, Some(top));
    }

    pub fn len(&self) -> usize {
        self.ops.len() + self.rooms.len()
    }

    pub fn write(&self, dir: &Path) -> std::io::Result<()> {
        let mut out = String::with_capacity(self.ops.len() * 24 + 256);
        out.push_str("{\"format\":\"cor-rail-works\",\"version\":1,\"palette\":");
        out.push_str(&serde_json::to_string(&self.palette).map_err(std::io::Error::other)?);
        out.push_str(",\"ops\":[");
        let index = |block: usize| if block == NATURAL_INDEX { -2 } else { block as i64 };
        for (i, op) in self.ops.iter().chain(&self.rooms).enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = match *op {
                Op::Fill { x, z, top, block, cap, depth } => {
                    write!(out, "[\"f\",{x},{z},{top},{block},{},{depth}]", index(cap))
                }
                Op::Cut { x, z, floor, cap } => write!(out, "[\"c\",{x},{z},{floor},{}]", cap.map_or(-1, index)),
                Op::Set { x, z, y0, y1, block } => write!(out, "[\"s\",{x},{z},{y0},{y1},{block}]"),
            };
        }
        out.push_str("]}");
        std::fs::write(dir.join(FILE_NAME), out)
    }
}

/// Ballast under a track along `pts` (x, rail height, z) that lies on ground levelled without
/// it: in a station, where only the tracks have a bed.
pub fn ballast(w: &mut Works, pts: &[[f64; 3]]) {
    let mut done = std::collections::HashSet::new();
    for pair in pts.windows(2) {
        let (a, b) = (V2::new(pair[0][0], pair[0][2]), V2::new(pair[1][0], pair[1][2]));
        let steps = (b.sub(a).len() * 2.0).ceil().max(1.0) as usize;
        for k in 0..=steps {
            let p = a.add(b.sub(a).scale(k as f64 / steps as f64));
            let rail = pair[0][1].round() as i32;
            for dx in -3..=3 {
                for dz in -3..=3 {
                    let (x, z) = (block(p.x) + dx, block(p.z) + dz);
                    let near = V2::new(x as f64, z as f64).sub(p).len() <= BALLAST;
                    if near && done.insert((x, z)) {
                        w.ballasted.insert((x, z), rail);
                        if w.slab {
                            w.slabbed.insert((x, z));
                        }
                        let top = if w.slabbed.contains(&(x, z)) { SLAB_TRACK } else { GRAVEL };
                        w.set(x, z, rail - 2, rail - 2, STONE);
                        w.set(x, z, rail - 1, rail - 1, top);
                    }
                }
            }
        }
    }
}

/// Everything a double-track line along `pts` (a block apart) with heights `prof` stands on.
///
/// `barrier` says for each point whether the line has noise barriers there, `slab` whether its
/// tracks lie on a concrete slab track instead of ballast, as high-speed lines often do.
pub fn line(w: &mut Works, pts: &[V2], prof: &Profile, barrier: &[bool], bed: f64, slab: bool) {
    let n = pts.len();
    let (edge, barrier_off) = (bed - EDGE_IN, bed + BARRIER_OUT);
    let tan = tangents(pts);
    let runs = prof.runs();
    let mut run_of = vec![0usize; n];
    for (r, &(a, b, _)) in runs.iter().enumerate() {
        run_of[a..=b].fill(r);
    }
    // How far out the earthworks of each point reach: as far as its slopes run.
    let depth: Vec<f64> = (0..n).map(|i| (prof.y[i] - prof.ground[i]).abs()).collect();
    // Points into a tunnel from its nearer mouth.
    let to_mouth = |i: usize| {
        let (first, last, _) = runs[run_of[i]];
        (i - first).min(last - i)
    };
    let reach: Vec<f64> = (0..n)
        .map(|i| match prof.kind[i] {
            Kind::Open => {
                let near = depth[i.saturating_sub(8)..(i + 9).min(n)].iter().fold(0.0, |a: f64, &b| a.max(b));
                // The depth is the survey's at the line's middle: on a hillside the ground beside it lies higher, and a
                // slope that stopped short would end in a cliff with its edge in steps like a row of pillars. Further
                // out costs nothing where the slope has met the ground: a cut over it or a fill under it does nothing.
                (bed + 6.0 + REACH_PER_DEPTH * near).min(REACH_MAX)
            }
            // A viaduct's cornice and the pilasters of its piers stand a block out from the deck.
            Kind::Bridge => bed + TIED_OUT + 0.5,
            // Near a portal the hill over the tunnel is graded back, as far out as its slope runs.
            Kind::Tunnel => bed + 3.0 + PORTAL_GRADE.saturating_sub(to_mouth(i)) as f64 * PORTAL_SPREAD,
        })
        .collect();

    // Each column belongs to the point of the line it lies nearest beside.
    let mut columns: HashMap<(i32, i32), (f64, usize)> = HashMap::new();
    for i in 0..n {
        let across = tan[i].right();
        let mid = pts[i];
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
    // Across a curve's outside, or a slanted line, the cross-sections of neighbouring points fan
    // apart: a column between two of them belongs to none. Left out it would stay a hole in an
    // embankment or a pillar in a cutting; it goes with its nearest neighbour.
    for _ in 0..3 {
        let mut gaps: Vec<((i32, i32), (f64, usize))> = Vec::new();
        for &(x, z) in columns.keys() {
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let c = (x + dx, z + dz);
                if columns.contains_key(&c) {
                    continue;
                }
                let at = |ox: i32, oz: i32| columns.get(&(c.0 + ox, c.1 + oz)).copied();
                let pairs = [(at(1, 0), at(-1, 0)), (at(0, 1), at(0, -1)), (at(1, 1), at(-1, -1)), (at(1, -1), at(-1, 1))];
                if let Some((a, b)) = pairs.into_iter().find_map(|(a, b)| a.zip(b)) {
                    gaps.push((c, if a.0 <= b.0 { a } else { b }));
                }
            }
        }
        if gaps.is_empty() {
            break;
        }
        columns.extend(gaps);
    }
    let mut sorted: Vec<((i32, i32), (f64, usize))> = columns.into_iter().collect();
    sorted.sort_by_key(|&(c, _)| c);

    // The block the rail lies in. Laid track keeps to whole heights at its anchors, up to
    // half a block off the plan: on level track both round alike, on a ramp the bed stays
    // under the lowest the track can lie, and the importer ballasts up to it.
    let rail_at = |i: usize| {
        let level = (prof.y[(i + 8).min(n - 1)] - prof.y[i.saturating_sub(8)]).abs() < 0.05;
        (if level { prof.y[i].round() } else { (prof.y[i] - 0.5).floor() }) as i32
    };
    let bridges: std::collections::BTreeMap<usize, Bridge> = runs
        .iter()
        .filter(|r| r.2 == Kind::Bridge)
        .map(|&(first, last, _)| {
            let height = depth[first..=last].iter().fold(0.0, |a: f64, &b| a.max(b));
            let wet = prof.wet[first..=last].iter().filter(|&&w| w).count();
            let bridge = Bridge::new(last - first + 1, height, wet);
            if std::env::var_os("RAILGEN_BRIDGES").is_some() {
                let (a, b) = (pts[first], pts[last]);
                let name = ["girder", "stone", "concrete", "truss", "tied"][bridge.design as usize];
                eprintln!("{name} {},{},{},{},{}", block(a.x), block(a.z), block(b.x), block(b.z), rail_at(first));
            }
            (first, bridge)
        })
        .collect();
    for ((x, z), (off, i)) in sorted {
        let rail = rail_at(i);
        let (first, last, _) = runs[run_of[i]];
        match prof.kind[i] {
            Kind::Open => {
                // A station's ballast, laid before the lines, stays as it is: the earthworks of a line leaving
                // beside it, a little higher or lower, would build steps of stone and ballast between its tracks.
                match w.ballasted.get(&(x, z)) {
                    Some(&other) if other != rail => continue,
                    Some(_) if off > bed + WALK => continue,
                    _ => {}
                }
                // Slab track has no ballast anywhere: its whole bed, walkways and shoulders are of smooth stone.
                if off <= bed + WALK {
                    w.bed(x, z, rail);
                    if slab {
                        w.set(x, z, rail - 1, rail - 1, SLAB_TRACK);
                    }
                } else if off <= bed + WALK + SHOULDER {
                    w.shoulder(x, z, rail, if slab { SLAB_TRACK } else { GRAVEL });
                } else {
                    w.slope(x, z, rail, off - bed - WALK);
                }
            }
            Kind::Bridge => {
                let design = bridges[&first].design;
                let part = bridges[&first].parts[i - first];
                // An arch bridge's deck is wider: its arches stand outside the overhead line's masts.
                let width = design.width(bed);
                if off > width {
                    // Beside a viaduct's deck: a course of dressed stone along it, and its piers stand out as pilasters.
                    if design == Design::Stone && off <= bed + 1.0 {
                        match part {
                            Some(_) => w.set(x, z, rail - 1, rail - 1, CORNICE),
                            None => w.fill(x, z, rail - 1, MASONRY, MASONRY, PIER_DEPTH),
                        }
                    }
                    continue;
                }
                w.cut(x, z, rail, None);
                w.set(x, z, rail - 1, rail - 1, DECK);
                w.mark(x, z, Col::Deck);
                match part {
                    Some((s, len)) => design.span(w, x, z, rail, s, len, off, width),
                    None => {
                        let end = i - first < PIER || last - i < PIER || !design.slender();
                        design.pier(w, x, z, rail, off, width, end)
                    }
                }
            }
            Kind::Tunnel => {
                // Short tunnels are old ones, of masonry with a sandstone portal; long ones are
                // concrete tubes. The portal is a ring around the mouth, two blocks thick.
                let (lining, portal) =
                    if last - first >= CONCRETE_TUNNEL { (TUBE, CONCRETE) } else { (MASONRY, PORTAL_STONE) };
                let mouth = i - first < 3 || last - i < 3;
                let (shell, ring) = (if mouth { portal } else { lining }, i32::from(mouth));
                let side = vault(bed - 0.5, bed);
                if off <= bed {
                    let room = vault(off, bed);
                    w.set(x, z, rail + room, rail + room + ring, shell);
                    // The room last of all, so another tunnel's wall crossing it does not close it.
                    w.room(x, z, rail - 2, rail - 2, STONE);
                    w.room(x, z, rail - 1, rail - 1, if slab { SLAB_TRACK } else { GRAVEL });
                    w.room(x, z, rail, rail + room - 1, AIR);
                    if off > bed - 1.0 {
                        // The escape walkway beside the tracks, level with a carriage's step.
                        w.room(x, z, rail, rail, WALKWAY);
                        w.mark(x, z, Col::Walkway);
                    }
                } else if off <= bed + 1.0 {
                    w.set(x, z, rail - 1, rail + side + ring, shell);
                    w.mark(x, z, Col::Wall);
                    if i % 12 == 0 && !mouth {
                        w.set(x, z, rail + 3, rail + 3, LIGHT);
                    }
                } else if mouth && off <= bed + 2.0 {
                    w.set(x, z, rail - 1, rail + side, shell);
                    w.mark(x, z, Col::Wall);
                }
                // The hill over the first blocks of a tunnel graded back from the portal: a slope rising from over
                // the vault, and to the sides, instead of a cliff above the mouth with its edge in steps.
                let into = to_mouth(i);
                if into < PORTAL_GRADE {
                    let crown = rail + vault(0.0, bed) + 3;
                    let aside = ((off - bed - 1.0).max(0.0) / CUT_SLOPE.1).floor() as i32;
                    w.cut(x, z, crown + into as i32 + aside, Some(NATURAL));
                }
            }
        }
    }

    // What stands on a bridge's edges follows them block by block, so that on a slanted line a
    // truss's diagonal or an arch has no gaps.
    for (&first, bridge) in &bridges {
        let at = |i: usize, v: f64| {
            let q = pts[i].add(tan[i].right().scale(v));
            (block(q.x), block(q.z))
        };
        // The highest the rail lies in each span.
        let mut crown: Vec<i32> = (0..bridge.parts.len()).map(|k| rail_at(first + k)).collect();
        let mut k = 0;
        while k < crown.len() {
            let Some((0, len)) = bridge.parts[k] else {
                k += 1;
                continue;
            };
            let high = crown[k..k + len].iter().copied().max().unwrap_or(crown[k]);
            crown[k..k + len].fill(high);
            k += len;
        }
        let last = first + bridge.parts.len() - 1;
        // Arches and trusses stand outside the railing, the masts and boards inside it, clear of their webs.
        let tied = matches!(bridge.design, Design::Tied | Design::Truss);
        let out = bridge.design.width(bed) - EDGE_IN;
        for side in [-edge, edge] {
            for (x, z, i) in beside(pts, &tan, first, last, side) {
                if tied {
                    // The railing where a parapet would be, the masts in it; the arches further out.
                    w.mark(x, z, Col::Parapet);
                    w.set(x, z, rail_at(i), rail_at(i), RAILING);
                } else {
                    bridge.design.edge(w, x, z, rail_at(i), crown[i - first], bridge.parts[i - first], tan[i]);
                }
                // A noise barrier on a bridge is of glass, over the parapet, where the line runs along a grid axis:
                // slanted, its panes would stand in steps.
                let axial = tan[i].x.abs().max(tan[i].z.abs()) > 0.97;
                if barrier[i] && bridge.design != Design::Truss && axial {
                    w.set(x, z, rail_at(i) + 1, rail_at(i) + 2, BARRIER_GLASS);
                }
            }
        }
        if tied {
            for side in [-out, out] {
                for (x, z, i) in beside(pts, &tan, first, last, side) {
                    if bridge.parts[i - first].is_some() {
                        bridge.design.edge(w, x, z, rail_at(i), crown[i - first], bridge.parts[i - first], tan[i]);
                    }
                }
            }
        }
        // A truss's two sides are joined over the trains where its posts stand.
        for (k, part) in bridge.parts.iter().enumerate() {
            let post = part.is_some_and(|(s, len)| s.min(len - 1 - s) % PANEL == 0);
            if bridge.design == Design::Truss && post {
                let top = crown[k] + PANEL as i32;
                for step in 0..=(4.0 * out) as usize {
                    let (x, z) = at(first + k, step as f64 / 2.0 - out);
                    w.set(x, z, top, top, STEEL);
                }
            }
        }
    }

    // Noise barriers beside the bed: a concrete footing down to the ground, panels between
    // posts over it. In a cutting the ground itself keeps the noise in.
    let mut i = 0;
    while i < n {
        let walled = |i: usize| barrier[i] && prof.kind[i] == Kind::Open && prof.y[i] - prof.ground[i] > -BARRIER_CUTTING;
        if !walled(i) {
            i += 1;
            continue;
        }
        let from = i;
        while i + 1 < n && walled(i + 1) {
            i += 1;
        }
        for side in [-barrier_off, barrier_off] {
            for (x, z, k) in beside(pts, &tan, from, i, side) {
                let rail = rail_at(k);
                w.mark(x, z, Col::Wall);
                w.fill(x, z, rail, BARRIER_FOOT, BARRIER_FOOT, 8);
                // Posts with panels between: two shades of green, and glass on top that lets the light through.
                if k % BARRIER_BAY == 0 {
                    w.set(x, z, rail + 1, rail + BARRIER_HEIGHT, BARRIER_POST);
                } else {
                    w.set(x, z, rail + 1, rail + BARRIER_HEIGHT - 2, BARRIER_PANEL);
                    w.set(x, z, rail + BARRIER_HEIGHT - 1, rail + BARRIER_HEIGHT - 1, BARRIER_BAND);
                    w.set(x, z, rail + BARRIER_HEIGHT, rail + BARRIER_HEIGHT, BARRIER_GLASS);
                }
            }
        }
        i += 1;
    }
}

/// The blocks that a line `v` beside the course's middle passes from point `a` through `b`,
/// each with its point. A step across a corner takes the block between along, so what is built
/// on them has no gaps.
fn beside(pts: &[V2], tan: &[V2], a: usize, b: usize, v: f64) -> Vec<(i32, i32, usize)> {
    let at = |i: usize| {
        let q = pts[i].add(tan[i].right().scale(v));
        (block(q.x), block(q.z))
    };
    let mut out = Vec::new();
    let mut last = at(a);
    for i in a..=b {
        let (x, z) = at(i);
        if x != last.0 && z != last.1 {
            out.push((last.0, z, i));
        }
        out.push((x, z, i));
        last = (x, z);
    }
    out
}

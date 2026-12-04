//! The overhead line: masts beside every track with a cantilever over it, and the contact wire
//! from one cantilever to the next, for Create: Pantographs & Wires. Written to
//! `rail_catenary.json`, which `/cor catenary` builds in the game.
//!
//! Each track is wired on its own: masts every so often along it, on the side away from the
//! other tracks, the arm alternately pulling the wire a little in and out (the zigzag that
//! spreads a pantograph's wear). In curves the masts stand closer, so the straight wire between
//! two of them stays over the pantograph.

use crate::geom::{block, V2};
use crate::net::Net;
use crate::works::Col;
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;

pub const FILE_NAME: &str = "rail_catenary.json";

/// Longest span between two masts: 60 to 65 m on a high-speed line in life (measured on the SFS
/// Mannheim–Stuttgart, median 58 m; Re 250 and Re 330 allow 65), at a quarter scale; the
/// mod's own wire coil allows 50.
const SPAN: f64 = 16.0;
/// Shortest span, in tight curves.
const SPAN_MIN: f64 = 8.0;
/// How far the straight wire may leave the track's middle between two masts in a curve: the
/// pantograph reaches 1.25 blocks to either side.
const SAG: f64 = 0.6;
/// The mast's middle from the track's middle, best first: two free blocks beside a train three
/// blocks wide, else one.
const MAST: [f64; 2] = [4.0, 3.5];
/// Closer where the mast takes the place of a bridge's parapet or truss post, or stands on a
/// tunnel's walkway: those stand there anyway.
const MAST_ON_STRUCTURE: [f64; 2] = [2.8, 2.7];
/// The cantilever block over the rail, and the contact wire below it.
const ARM_HEIGHT: i32 = 7;
const WIRE_BELOW: f64 = 0.6;
/// Least distance of a mast from any other track's middle: a free block beside its trains.
const CLEAR: f64 = 3.5;
/// Least distance of a mast from a signal's mast or a board's post, and of the arm over the track
/// from one: the arm must not cross a signal's head.
const SIGNAL_CLEAR: f64 = 2.5;
const ARM_SIGNAL_CLEAR: f64 = 1.5;
/// How many blocks a mast may move along the track from where its span would put it, to find a
/// free place (a bridge's truss posts stand eight apart).
const SHIFT: usize = 4;
/// Longest wire between two masts that had to move: longer, the wire ends at the one and begins
/// again at the other.
const SPAN_MAX: f64 = SPAN + 4.0;
/// How far right of its track a signal or board stands, as Create Managed Railways sets it.
const SIGNAL_OUT: f64 = 3.0;

struct Arm {
    /// The cantilever block; the mast stands in the block behind it, away from the track.
    pos: [i32; 3],
    /// Way the arm points, in sixteenths of a turn from south, as the mod turns blocks: a facing
    /// (south, west, north, east) and 22.5° steps from it.
    yaw16: u32,
    width: f64,
    /// 0 middle, 1 the wire pulled toward the mast, 2 pushed away.
    stagger: u8,
    /// The zigzag of a second arm beside the first, where two wires overlap at the end of a
    /// tension section.
    second: Option<u8>,
    /// The mast's block, of Pantographs & Wires.
    mast: &'static str,
    /// How far below the cantilever block the wire hangs: further for the upper of two on one mast.
    depth: f64,
    /// On a main line: a feeder wire runs over its mast's top.
    main: bool,
    /// The cantilever sits on another track's mast, above that one's.
    shares: bool,
}

/// A contact wire from one arm to the next: arm, which of its arms, arm, which of its arms.
#[derive(Clone, Copy)]
struct Span {
    a: usize,
    ia: u8,
    b: usize,
    ib: u8,
}

/// A tensioning device hanging on an arm's mast, toward a way in sixteenths of a turn (a facing),
/// and the arm and which of its arms whose wire ends in it.
struct Tensioner {
    mast: usize,
    toward: u32,
    arm: usize,
    index: u8,
}

/// Length of a tension section: about 1.5 km in life, at a quarter scale. At its end the wires of
/// two sections run side by side over two spans, each ending in a tensioning device.
const SECTION: f64 = 375.0;

/// Masts of steel H-beams on the main lines and on bridges, of concrete on branch lines and in
/// the yards, as the Bundesbahn built them.
const STEEL_MAST: &str = "h_beam_mast_galvanized";
const CONCRETE_MAST: &str = "concrete_post";
/// The masts that hold a tensioning device, a wire's end anchored on them: of lattice, the only
/// mast both a cantilever and a device fit on.
const ANCHOR_MAST: &str = "lattice_mast_galvanized";

pub struct Catenary {
    arms: Vec<Arm>,
    spans: Vec<Span>,
    tensioners: Vec<Tensioner>,
    /// Feeder wires from the top of one arm's mast to the next one's.
    feeders: Vec<(usize, usize)>,
}

/// Masts of two tracks this near stand as one: the second track's cantilever on the first one's
/// mast, above its cantilever, where it reaches; else the second mast keeps this far off.
const MAST_SHARE: f64 = 2.5;
/// Farthest a cantilever of the mod reaches from its mast to the wire, with the half block it
/// counts more.
const REACH: f64 = 6.5;

/// The overhead line for every track of `net`, its masts clear of what `cols` says the works build.
pub fn plan(net: &Net, cols: &HashMap<(i32, i32), Col>) -> Catenary {
    // Every track as points a block apart, to keep masts clear of the others.
    let lines: Vec<Vec<[f64; 3]>> = net.tracks.iter().map(|t| densify(&t.pts)).collect();
    let mut near: HashMap<(i32, i32), Vec<(usize, V2)>> = HashMap::new();
    for (k, pts) in lines.iter().enumerate() {
        for p in pts {
            near.entry(((p[0] / 8.0).floor() as i32, (p[2] / 8.0).floor() as i32)).or_default().push((k, V2::new(p[0], p[2])));
        }
    }
    // Where each signal and board stands: its feature lies on the track, the mast or post three
    // blocks right of the way of travel (left, or on a bridge, both sides).
    let mut signals: Vec<V2> = Vec::new();
    for f in &net.features {
        let tag = |key: &str| f.tags.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str());
        if tag("railway") != Some("signal") {
            continue;
        }
        let here = V2::new(f.pos[0], f.pos[2]);
        let Some(track) = net.tracks.iter().find(|t| t.id == f.way) else { continue };
        let ahead = heading(&track.pts, &f.pos);
        let ahead = if tag("railway:signal:direction") == Some("backward") { ahead.scale(-1.0) } else { ahead };
        let sides: &[f64] = match tag("railway:signal:position") {
            Some("in_track") => &[0.0],
            Some("left") => &[-1.0],
            Some("bridge") => &[1.0, -1.0],
            _ => &[1.0],
        };
        for side in sides {
            signals.push(here.add(ahead.right().scale(side * SIGNAL_OUT)));
        }
    }
    let col = |p: V2| cols.get(&(block(p.x), block(p.z))).copied();
    // A column the works leave alone beside a bridge is air: nothing to stand on.
    let beside_bridge = |p: V2| {
        let (x, z) = (block(p.x), block(p.z));
        (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (x + dx, z + dz))).any(|c| {
            matches!(cols.get(&c), Some(Col::Deck | Col::Parapet | Col::TrussPost))
        })
    };
    // Whether a mast may stand at `mast`, `out` from the middle of track `own` at `here`.
    let free = |own: usize, here: V2, mast: V2, out: f64| {
        let ground = match col(mast) {
            Some(Col::Wall) => false,
            Some(Col::Parapet | Col::TrussPost | Col::Walkway) => true,
            Some(Col::Deck | Col::Platform) => out >= MAST[1],
            None => out >= MAST[1] && !beside_bridge(mast),
        };
        let (cx, cz) = ((mast.x / 8.0).floor() as i32, (mast.z / 8.0).floor() as i32);
        let tracks_clear = (cx - 1..=cx + 1)
            .flat_map(|x| (cz - 1..=cz + 1).map(move |z| (x, z)))
            .filter_map(|c| near.get(&c))
            .flatten()
            .all(|(k, q)| *k == own || q.sub(mast).len() >= CLEAR);
        // Clear of signals, and the arm from the mast over the track clear of their heads.
        let signals_clear = signals
            .iter()
            .all(|s| s.sub(mast).len() >= SIGNAL_CLEAR && segment_distance(*s, mast, here) >= ARM_SIGNAL_CLEAR);
        ground && tracks_clear && signals_clear
    };

    let mut arms: Vec<Arm> = Vec::new();
    let mut taken: std::collections::HashSet<(i32, i32)> = std::collections::HashSet::new();
    let mut spans = Vec::new();
    let mut tensioners = Vec::new();
    let mut feeders = Vec::new();
    // Every mast set: its middle, the way its arm points, its arm, and whether a second arm sits on it.
    let mut masts: HashMap<(i32, i32), (V2, V2, usize, bool)> = HashMap::new();
    // Where each arm's wire runs over its track, and each track's arms in order.
    let mut wire_at: Vec<V2> = Vec::new();
    let mut own: Vec<Vec<usize>> = vec![Vec::new(); lines.len()];
    for (k, pts) in lines.iter().enumerate() {
        if pts.len() < 2 {
            continue;
        }
        // The masts of one wire, in order: a gap no mast could fill ends it.
        let mut run: Vec<(usize, V2)> = Vec::new();
        // The track point of the last mast set.
        let mut last_j = 0usize;
        let mut i: usize = 0;
        let mut count = 0u32;
        loop {
            // Where the span puts the mast, else a few blocks before or after it.
            let tries = std::iter::once(i)
                .chain((1..=SHIFT).flat_map(|d| [i.checked_sub(d), Some(i + d)]).flatten())
                .filter(|&j| j < pts.len());
            let mut placed = None;
            let mut shared: Option<((i32, i32), V2)> = None;
            'find: for j in tries {
                let p = pts[j];
                let here = V2::new(p[0], p[2]);
                let ahead = V2::new(pts[(j + 1).min(pts.len() - 1)][0], pts[(j + 1).min(pts.len() - 1)][2])
                    .sub(V2::new(pts[j.saturating_sub(1)][0], pts[j.saturating_sub(1)][2]))
                    .norm();
                // Right of the way the track is drawn, else left.
                for out in MAST.into_iter().chain(MAST_ON_STRUCTURE) {
                    for side in [1.0, -1.0] {
                        let mast = here.add(ahead.right().scale(side * out));
                        let toward = ahead.right().scale(-side);
                        let cant = mast.add(toward);
                        let column = (block(mast.x), block(mast.z));
                        let close = out < MAST[1];
                        if close && !matches!(col(mast), Some(Col::Parapet | Col::TrussPost | Col::Walkway)) {
                            continue;
                        }
                        // Another track's mast near: share it where its arm points the same way and a second
                        // cantilever on it reaches this track; else keep off.
                        let near = (-3..=3)
                            .flat_map(|dx| (-3..=3).map(move |dz| (column.0 + dx, column.1 + dz)))
                            .filter_map(|c| masts.get(&c).map(|m| (c, *m)))
                            .find(|(_, (other, _, _, _))| other.sub(mast).len() < MAST_SHARE);
                        if let Some((c, (other, way, _, double))) = near {
                            let reach = other.sub(here).len() - 0.5;
                            if shared.is_none() && !double && way.dot(toward) > 0.95 && reach <= REACH && reach >= MAST[1] - 0.5 {
                                shared = Some((c, here));
                                placed = Some((p, here, other, way, j));
                                break 'find;
                            }
                            continue;
                        }
                        if taken.contains(&column) || taken.contains(&(block(cant.x), block(cant.z))) || !free(k, here, mast, out) {
                            continue;
                        }
                        placed = Some((p, here, mast, toward, j));
                        break 'find;
                    }
                }
            }
            if let Some((p, here, mast, toward, j)) = placed {
                let rail = p[1].round() as i32;
                // The cantilever block is the one next to the mast's, toward the track; on a shared mast the
                // one over the other track's, the wire hanging lower to its own track's height.
                let cant = mast.add(toward);
                let (pos, depth) = match shared {
                    Some((c, _)) => {
                        let under = arms[masts[&c].2].pos;
                        let y = under[1] + 1;
                        ([under[0], y, under[2]], WIRE_BELOW + f64::from(y - (rail + ARM_HEIGHT)))
                    }
                    None => ([block(cant.x), rail + ARM_HEIGHT, block(cant.z)], WIRE_BELOW),
                };
                taken.insert((block(mast.x), block(mast.z)));
                taken.insert((pos[0], pos[2]));
                // Minecraft's yaw: south 0°, west 90°, north 180°, east 270°.
                let yaw = (-toward.x).atan2(toward.z);
                let yaw16 = (yaw.to_degrees().rem_euclid(360.0) / 22.5).round() as u32 % 16;
                // From the mast's middle to the wire, the mod counts half a block more.
                let width = (mast.sub(here).len() - 0.5).clamp(1.5, 6.5);
                let main = net.tracks[k].tags.iter().any(|(key, v)| *key == "usage" && v == "main")
                    && !net.tracks[k].tags.iter().any(|(key, _)| *key == "service");
                // The feeder runs on through the stations, over the masts of their platform tracks.
                let fed = main || net.tracks[k].tags.iter().any(|(key, v)| *key == "service" && v == "siding");
                let structure = matches!(col(mast), Some(Col::Parapet | Col::TrussPost | Col::Deck));
                let material = if main || structure { STEEL_MAST } else { CONCRETE_MAST };
                let shares = shared.is_some();
                arms.push(Arm {
                    pos,
                    yaw16,
                    width,
                    stagger: if count % 2 == 0 { 1 } else { 2 },
                    second: None,
                    mast: material,
                    depth,
                    main: fed && !shares,
                    shares,
                });
                let index = arms.len() - 1;
                match shared {
                    Some((c, _)) => {
                        masts.get_mut(&c).expect("a shared mast is known").3 = true;
                    }
                    None => {
                        masts.insert((block(mast.x), block(mast.z)), (mast, toward, index, false));
                    }
                }
                count += 1;
                // A wire only to a mast near enough: past a gap no mast could fill, it begins anew.
                // Past a gap no mast could fill (tracks close beside between two turnouts), a wire may still run
                // on where the track is straight enough for it to stay over the pantograph.
                let gap = run.last().map(|&(_, there)| there.sub(here).len()).unwrap_or(0.0);
                let straight = || {
                    let (a, b) = (V2::new(pts[last_j][0], pts[last_j][2]), here);
                    let chord = b.sub(a);
                    let len = chord.len().max(1e-6);
                    pts[last_j.min(j)..=last_j.max(j)]
                        .iter()
                        .all(|q| (V2::new(q[0], q[2]).sub(a).cross(chord) / len).abs() <= SAG)
                };
                if gap > SPAN_MAX && !(gap <= TURNOUT_SPAN && straight()) {
                    wire(&std::mem::take(&mut run), &mut arms, &mut spans, &mut tensioners, &mut feeders);
                }
                run.push((index, here));
                last_j = j;
                wire_at.push(here);
                own[k].push(index);
            }
            if i == pts.len() - 1 {
                break;
            }
            i = next(pts, i);
        }
        wire(&run, &mut arms, &mut spans, &mut tensioners, &mut feeders);
    }
    turnouts(&lines, &own, &wire_at, &mut spans);
    Catenary { arms, spans, tensioners, feeders }
}

/// How far from a track's end the wire of a neighbouring track's cantilever may be taken, and
/// longest a wire through a turnout may run with no mast between.
const TURNOUT_REACH: f64 = 18.0;
const TURNOUT_SPAN: f64 = 64.0;
/// Farthest beside a track's line, at its end, the cantilever its wire is taken from may lie.
const TURNOUT_SIDE: f64 = 1.5;

/// The wires of tracks through turnouts and crossovers: between tracks close beside them they have
/// no room for masts of their own at an end, or none at all. Their wire comes from the cantilever
/// of the track they branch off, nearest the turnout, as in life, and runs on to their own first
/// mast, or straight to the cantilever at their other end where the track is straight enough.
fn turnouts(lines: &[Vec<[f64; 3]>], own: &[Vec<usize>], wire_at: &[V2], spans: &mut Vec<Span>) {
    let mut cells: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for (a, p) in wire_at.iter().enumerate() {
        cells.entry(((p.x / 16.0).floor() as i32, (p.z / 16.0).floor() as i32)).or_default().push(a);
    }
    // Only a cantilever on the track's own line, where the track it branches off or goes on as runs: one over a
    // track beside it would pull the wire across between the two.
    let nearest = |p: V2, dir: V2, mine: &[usize]| {
        let (cx, cz) = ((p.x / 16.0).floor() as i32, (p.z / 16.0).floor() as i32);
        (cx - 1..=cx + 1)
            .flat_map(|x| (cz - 1..=cz + 1).map(move |z| (x, z)))
            .filter_map(|c| cells.get(&c))
            .flatten()
            .filter(|a| !mine.contains(a))
            .filter(|&&a| wire_at[a].sub(p).cross(dir).abs() <= TURNOUT_SIDE)
            .map(|&a| (wire_at[a].sub(p).len(), a))
            .filter(|&(d, _)| d <= TURNOUT_REACH)
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, a)| a)
    };
    let span = |a: usize, b: usize| Span { a, ia: 0, b, ib: 0 };
    for (k, pts) in lines.iter().enumerate() {
        if pts.len() < 2 {
            continue;
        }
        let flat = |q: &[f64; 3]| V2::new(q[0], q[2]);
        let (start, end) = (flat(&pts[0]), flat(pts.last().unwrap()));
        let n = pts.len();
        let (start_dir, end_dir) = (flat(&pts[1.min(n - 1)]).sub(start).norm(), end.sub(flat(&pts[n.saturating_sub(2)])).norm());
        let mine = &own[k];
        match (mine.first(), mine.last()) {
            (Some(&first), Some(&last)) => {
                if wire_at[first].sub(start).len() > 4.0 {
                    if let Some(a) = nearest(start, start_dir, mine).filter(|&a| wire_at[a].sub(wire_at[first]).len() <= SPAN_MAX) {
                        spans.push(span(a, first));
                    }
                }
                if wire_at[last].sub(end).len() > 4.0 {
                    if let Some(b) = nearest(end, end_dir, mine).filter(|&b| wire_at[b].sub(wire_at[last]).len() <= SPAN_MAX) {
                        spans.push(span(last, b));
                    }
                }
            }
            _ => {
                let (Some(a), Some(b)) = (nearest(start, start_dir, mine), nearest(end, end_dir, mine)) else { continue };
                let (pa, pb) = (wire_at[a], wire_at[b]);
                let chord = pb.sub(pa);
                let len = chord.len();
                // Straight enough: the wire between stays over the pantograph all along.
                let off = pts.iter().map(|q| (flat(q).sub(pa).cross(chord) / len.max(1e-6)).abs()).fold(0.0, f64::max);
                if a != b && len <= TURNOUT_SPAN && off <= SAG * 2.0 {
                    spans.push(span(a, b));
                }
            }
        }
    }
}

/// The wires along one row of masts: a section every `SECTION` blocks, two sections overlapping
/// over the two spans between masts `k` and `k + 1`, which carry an arm for each. The ending
/// wire goes on to a tensioning device on mast `k + 2`, the beginning one comes from one on mast
/// `k - 1`.
fn wire(run: &[(usize, V2)], arms: &mut [Arm], spans: &mut Vec<Span>, tensioners: &mut Vec<Tensioner>, feeders: &mut Vec<(usize, usize)>) {
    // A feeder wire over the masts of a main line, from each to the next of its own.
    for w in run.windows(2) {
        let (a, b) = (w[0].0, w[1].0);
        if arms[a].main && arms[b].main {
            feeders.push((a, b));
        }
    }
    let span = |a: usize, b: usize| Span { a: run[a].0, ia: 0, b: run[b].0, ib: 0 };
    let toward = |from: usize, to: usize| {
        let v = run[to].1.sub(run[from].1);
        // A facing: the device hangs on the mast's side toward the other mast.
        let yaw = (-v.x).atan2(v.z).to_degrees().rem_euclid(360.0);
        ((yaw / 90.0).round() as u32 % 4) * 4
    };
    let mut walked = 0.0;
    let mut k = 1;
    while k < run.len() {
        walked += run[k].1.sub(run[k - 1].1).len();
        // An overlap needs a mast before it and one after it.
        if walked < SECTION || k + 2 >= run.len() {
            spans.push(span(k - 1, k));
            k += 1;
            continue;
        }
        let (m0, m1, m2, m3) = (k - 1, k, k + 1, k + 2);
        for m in [m1, m2] {
            let arm = &mut arms[run[m].0];
            arm.second = Some(if arm.stagger == 1 { 2 } else { 1 });
        }
        // Where the mast is shared, the other track's cantilever decides it.
        if !arms[run[m0].0].shares {
            arms[run[m0].0].mast = ANCHOR_MAST;
        }
        if !arms[run[m3].0].shares {
            arms[run[m3].0].mast = ANCHOR_MAST;
        }
        // The ending wire on the first arms, on to a device on the mast after the overlap.
        spans.push(span(m0, m1));
        spans.push(span(m1, m2));
        tensioners.push(Tensioner { mast: run[m3].0, toward: toward(m3, m2), arm: run[m2].0, index: 0 });
        // The beginning wire from a device on the mast before it, on the second arms.
        tensioners.push(Tensioner { mast: run[m0].0, toward: toward(m0, m1), arm: run[m1].0, index: 1 });
        spans.push(Span { a: run[m1].0, ia: 1, b: run[m2].0, ib: 1 });
        spans.push(Span { a: run[m2].0, ia: 1, b: run[m3].0, ib: 0 });
        walked = 0.0;
        k = m3 + 1;
    }
}

/// Distance of `p` from the segment `a`–`b`.
fn segment_distance(p: V2, a: V2, b: V2) -> f64 {
    let d = b.sub(a);
    let t = if d.dot(d) < 1e-9 { 0.0 } else { (p.sub(a).dot(d) / d.dot(d)).clamp(0.0, 1.0) };
    a.add(d.scale(t)).sub(p).len()
}

/// The next mast's point after `i`: as far as the wire, straight between the two, stays within
/// `SAG` of the track, and no further than `SPAN`; the track's end if that is nearer.
fn next(pts: &[[f64; 3]], i: usize) -> usize {
    let flat = |k: usize| V2::new(pts[k][0], pts[k][2]);
    let mut best = (i + SPAN_MIN as usize).min(pts.len() - 1);
    for j in (i + SPAN_MIN as usize)..=(i + SPAN as usize).min(pts.len() - 1) {
        let (a, b) = (flat(i), flat(j));
        let chord = b.sub(a);
        let len = chord.len().max(1e-6);
        let off = (i..=j).map(|k| (flat(k).sub(a).cross(chord) / len).abs()).fold(0.0, f64::max);
        if off > SAG {
            break;
        }
        best = j;
    }
    // Not a short last span: share out the rest.
    if pts.len() - 1 - best < SPAN_MIN as usize {
        return pts.len() - 1;
    }
    best
}

/// The track's points a block apart.
/// The way a track is drawn at the point nearest to `p`, flat.
fn heading(pts: &[[f64; 3]], p: &[f64; 3]) -> V2 {
    let at = V2::new(p[0], p[2]);
    let mut best = (f64::MAX, V2::new(1.0, 0.0));
    for w in pts.windows(2) {
        let (a, b) = (V2::new(w[0][0], w[0][2]), V2::new(w[1][0], w[1][2]));
        let d = b.sub(a);
        if d.len() < 1e-9 {
            continue;
        }
        let t = (at.sub(a).dot(d) / d.dot(d)).clamp(0.0, 1.0);
        let dist = a.add(d.scale(t)).sub(at).len();
        if dist < best.0 {
            best = (dist, d.norm());
        }
    }
    best.1
}

fn densify(pts: &[[f64; 3]]) -> Vec<[f64; 3]> {
    let mut out = vec![pts[0]];
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = ((b[0] - a[0]).powi(2) + (b[2] - a[2]).powi(2)).sqrt();
        let n = len.ceil().max(1.0) as usize;
        for k in 1..=n {
            let t = k as f64 / n as f64;
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]);
        }
    }
    out
}

impl Catenary {
    pub fn masts(&self) -> usize {
        self.arms.len()
    }

    pub fn tensioners(&self) -> usize {
        self.tensioners.len()
    }

    pub fn write(&self, dir: &Path) -> std::io::Result<()> {
        let arms: Vec<_> = self
            .arms
            .iter()
            .map(|a| {
                let staggers: Vec<u8> = std::iter::once(a.stagger).chain(a.second).collect();
                json!([a.pos[0], a.pos[1], a.pos[2], a.yaw16, (a.width * 100.0).round() / 100.0, a.depth, staggers, a.mast])
            })
            .collect();
        let spans: Vec<_> = self.spans.iter().map(|s| json!([s.a, s.b, s.ia, s.ib])).collect();
        let tensioners: Vec<_> = self.tensioners.iter().map(|t| json!([t.mast, t.toward, t.arm, t.index])).collect();
        let feeders: Vec<_> = self.feeders.iter().map(|&(a, b)| json!([a, b])).collect();
        let root = json!({
            "format": "cor-rail-catenary",
            "version": 2,
            // Each arm: cantilever x, y, z; yaw in sixteenths of a turn from south; width from the
            // mast to the wire; the wire's depth below the arm; the zigzag of each of its arms (0
            // middle, 1 in, 2 out); the mast's block.
            "arms": arms,
            // Each span: from arm, to arm, which arm of the first, which of the second.
            "spans": spans,
            // Each device: on the mast of arm, toward a facing in sixteenths of a turn, and the arm
            // and which of its arms whose wire it holds.
            "tensioners": tensioners,
            // Each feeder wire: from the top of the mast of arm, to that of arm.
            "feeders": feeders,
        });
        let file = std::io::BufWriter::new(std::fs::File::create(dir.join(FILE_NAME))?);
        serde_json::to_writer(file, &root).map_err(std::io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_straight_track_gets_masts_at_most_a_span_apart_and_a_wire_between_each() {
        let mut net = Net::default();
        let (a, b) = (net.id(), net.id());
        net.track(vec![], vec![[0.5, 64.0, 0.5], [200.5, 64.0, 0.5]], a, b);
        let c = plan(&net, &HashMap::new());
        // At most a span apart, the last mast at the track's end.
        let xs: Vec<i32> = c.arms.iter().map(|a| a.pos[0]).collect();
        assert!(xs.windows(2).all(|w| w[1] - w[0] <= SPAN as i32), "{xs:?}");
        // At x 200.5, in the block a half up as all of railgen rounds it.
        assert_eq!(*xs.last().unwrap(), 201);
        assert_eq!(c.spans.len(), c.arms.len() - 1);
        assert!(c.tensioners.is_empty(), "200 blocks are one section");
        // Along +x the right is +z: the masts there, the arms pointing back to the track (north).
        assert!(c.arms.iter().all(|arm| arm.pos[2] == 4 && arm.yaw16 == 8), "{:?}", c.arms.iter().map(|a| (a.pos, a.yaw16)).collect::<Vec<_>>());
        assert!(c.arms.windows(2).all(|w| w[0].stagger != w[1].stagger), "the zigzag alternates");
    }

    #[test]
    fn in_a_curve_masts_stand_closer() {
        let mut net = Net::default();
        let (a, b) = (net.id(), net.id());
        let r = 160.0;
        let pts = (0..=40).map(|k| {
            let t = k as f64 / 40.0 * std::f64::consts::FRAC_PI_2;
            [r * t.sin(), 64.0, r - r * t.cos()]
        });
        net.track(vec![], pts.collect(), a, b);
        let c = plan(&net, &HashMap::new());
        let quarter = std::f64::consts::FRAC_PI_2 * r;
        assert!(c.arms.len() as f64 > quarter / SPAN + 2.0, "{} masts on {quarter:.0} blocks", c.arms.len());
    }

    #[test]
    fn a_long_track_has_tension_sections_that_overlap() {
        let mut net = Net::default();
        let (a, b) = (net.id(), net.id());
        net.track(vec![], vec![[0.5, 64.0, 0.5], [1000.5, 64.0, 0.5]], a, b);
        let c = plan(&net, &HashMap::new());
        // Two overlaps in 1000 blocks, each with two masts of two arms and two devices.
        let doubled = c.arms.iter().filter(|a| a.second.is_some()).count();
        assert_eq!(doubled, 4);
        assert_eq!(c.tensioners.len(), 4);
        // An overlap's three gaps carry four wires.
        assert_eq!(c.spans.len(), c.arms.len() - 1 + 2);
        // Along +x the devices hang toward the overlap: west (yaw 90°, 4) or east (270°, 12).
        assert!(c.tensioners.iter().all(|t| t.toward == 4 || t.toward == 12));
        // Each wire's second arm is used only where there is one.
        assert!(c.spans.iter().all(|s| (s.ia == 0 || c.arms[s.a].second.is_some()) && (s.ib == 0 || c.arms[s.b].second.is_some())));
    }
}

//! `--create-rails`: one even height profile per railway line, worked out before any rail is
//! laid. A railway runs at a steady gradient over kilometres and the ground is cut and filled to
//! it, bridged where it lies too low and tunnelled where it lies too high; arnis otherwise lays
//! each way close to its own ground, a block up or down every few blocks, which Create's track
//! shows as waves. The at-grade beds, the bridge decks and the tunnel floors all keep to it.
//!
//! Ways that only meet end to end are joined into lines, the most important first (high-speed,
//! main line, the rest, longest first). Each line follows the ground on open track and runs
//! straight across bridges and through tunnels, is averaged over a long window and held to the
//! steepest gradient its kind of line allows. A line touching one already done keeps its height
//! there, and one running beside it (same kind of structure, same layer) takes its height, so
//! the tracks of a double-track line or a viaduct lie level with each other.
//!
//! Stations and yards, where three or more tracks run side by side, are worked out first and
//! each gets one plane: level across its tracks, rising along them as its ground does. Their
//! tracks keep to it wherever they can still ramp at their own grade to a switch, a bridge or a
//! tunnel that lies otherwise, so neighbouring tracks step up or down together, not one by one.

use crate::element_processing::rail_track::track_cells;
use crate::element_processing::rail_track::TrackLevel;
use crate::element_processing::railways::{renders_as_rail_bridge, track_level};
use crate::osm_parser::{ProcessedElement, ProcessedWay};
use fnv::FnvHashMap;
use once_cell::sync::Lazy;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

/// Rail block heights per cell of `track_cells(way)`, by way id.
pub type Grades = FnvHashMap<u64, Vec<i32>>;

static GRADES: Lazy<RwLock<Option<Arc<Grades>>>> = Lazy::new(|| RwLock::new(None));

/// Makes `grades` the profile this run's rails keep to; `None` lets arnis lay them as usual.
pub fn install(grades: Option<Grades>) {
    if let Ok(mut slot) = GRADES.write() {
        *slot = grades.map(Arc::new);
    }
}

/// The planned rail heights of a way, one per track cell, if there is a plan.
pub fn of(way: u64) -> Option<Vec<i32>> {
    GRADES
        .read()
        .ok()
        .and_then(|g| g.as_ref().and_then(|g| g.get(&way).cloned()))
}

/// Least clearance of a bridge deck over the ground under it.
const BRIDGE_CLEARANCE: f64 = 2.0;
/// How far around a cell a line already done counts as running beside it.
const BESIDE: i32 = 5;
/// Farthest a track beside may lie above or below this one's ground and still set its height.
const BESIDE_REACH: f64 = 3.0;
/// Sharpest turn at a joint a line still runs on through.
const THROUGH_DEG: f64 = 30.0;
/// Cells back from a way's end its heading there is taken over.
const HEADING_CELLS: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Structure {
    Ground,
    Bridge,
    Tunnel,
}

/// How steep a line may climb and over how many cells either side its heights are averaged.
fn line_class(way: &ProcessedWay) -> (f64, usize, u8) {
    let tag = |k: &str| way.tags.get(k).map(String::as_str);
    let maxspeed = tag("maxspeed")
        .and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let high_speed = tag("highspeed") == Some("yes") || maxspeed >= 200;
    if high_speed {
        (0.025, 150, 0)
    } else if tag("usage") == Some("main") {
        (0.035, 100, 1)
    } else if matches!(
        tag("service"),
        Some("yard" | "siding" | "spur" | "crossover")
    ) {
        // Station and yard tracks lie nearly level.
        (0.02, 30, 3)
    } else {
        (0.05, 40, 2)
    }
}

struct TrackWay<'a> {
    way: &'a ProcessedWay,
    cells: Vec<(i32, i32)>,
    /// The cell each node lies on.
    node_cells: Vec<usize>,
    structure: Structure,
    layer: i32,
}

/// Works the profiles out from the elements and the ground (`ground(x, z)`, the terrain height).
pub fn plan(elements: &[ProcessedElement], ground: impl Fn(i32, i32) -> i32) -> Grades {
    let mut ways: Vec<TrackWay> = elements
        .iter()
        .filter_map(|e| match e {
            ProcessedElement::Way(w) => track_level(w).map(|level| (w, level)),
            _ => None,
        })
        .filter_map(|(w, level)| {
            let (cells, node_cells) = track_cells(w);
            (cells.len() >= 2).then(|| TrackWay {
                node_cells,
                structure: if level == TrackLevel::Tunnel {
                    Structure::Tunnel
                } else if renders_as_rail_bridge(w) {
                    Structure::Bridge
                } else {
                    Structure::Ground
                },
                layer: w
                    .tags
                    .get("layer")
                    .and_then(|l| l.parse().ok())
                    .unwrap_or(0),
                cells,
                way: w,
            })
        })
        .collect();
    // Most important first, then longest.
    ways.sort_by_key(|t| (line_class(t.way).2, std::cmp::Reverse(t.cells.len())));
    let yard_heights = yards(&ways, &ground);

    // Ends of ways by node, to join ways that only meet end to end.
    let mut ends: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut anywhere: HashMap<u64, usize> = HashMap::new();
    for (i, t) in ways.iter().enumerate() {
        for n in &t.way.nodes {
            *anywhere.entry(n.id).or_default() += 1;
        }
        for n in [t.way.nodes.first(), t.way.nodes.last()]
            .into_iter()
            .flatten()
        {
            ends.entry(n.id).or_default().push(i);
        }
    }
    // The way a line runs on into at `node`, where way `from` ends: of the ways ending there, the
    // one carrying on straightest, within `THROUGH_DEG`. At a switch that is the through line; a
    // branch starts a line of its own, which then keeps the through line's height at the switch.
    let heading = |w: usize, node: u64, arriving: bool| -> (f64, f64) {
        let cells = &ways[w].cells;
        let n = cells.len();
        let k = HEADING_CELLS.min(n - 1);
        let at_first = ways[w].way.nodes.first().map(|x| x.id) == Some(node);
        let (end, inner) = if at_first {
            (cells[0], cells[k])
        } else {
            (cells[n - 1], cells[n - 1 - k])
        };
        let (dx, dz) = if arriving {
            (end.0 - inner.0, end.1 - inner.1)
        } else {
            (inner.0 - end.0, inner.1 - end.1)
        };
        let len = ((dx * dx + dz * dz) as f64).sqrt().max(1e-9);
        (dx as f64 / len, dz as f64 / len)
    };
    let joins_on = |node: u64, from: usize, done: &[bool]| -> Option<usize> {
        let at = ends.get(&node)?;
        let into = heading(from, node, true);
        at.iter()
            .copied()
            .filter(|&j| j != from && !done[j])
            .map(|j| {
                let out = heading(j, node, false);
                (j, into.0 * out.0 + into.1 * out.1)
            })
            .filter(|&(_, cos)| cos >= THROUGH_DEG.to_radians().cos())
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(j, _)| j)
    };

    let mut done = vec![false; ways.len()];
    let mut assigned: FnvHashMap<(i32, i32), (f64, Structure, i32)> = FnvHashMap::default();
    let mut node_heights: FnvHashMap<u64, f64> = FnvHashMap::default();
    let mut grades = Grades::default();
    for start in 0..ways.len() {
        if done[start] {
            continue;
        }
        // The line: ways in order, each with whether it runs backwards.
        let mut line: Vec<(usize, bool)> = vec![(start, false)];
        done[start] = true;
        for forward in [true, false] {
            loop {
                let &(last, back) = if forward { line.last() } else { line.first() }.unwrap();
                let nodes = &ways[last].way.nodes;
                // The node at the line's open end on this side.
                let end_node = if forward != back {
                    nodes.last()
                } else {
                    nodes.first()
                };
                let Some(node) = end_node.map(|n| n.id) else {
                    break;
                };
                let Some(next) = joins_on(node, last, &done) else {
                    break;
                };
                let next_nodes = &ways[next].way.nodes;
                // Runs on from its first node when that is the shared one.
                let starts_here = next_nodes.first().map(|n| n.id) == Some(node);
                done[next] = true;
                if forward {
                    line.push((next, !starts_here));
                } else {
                    line.insert(0, (next, starts_here));
                }
            }
        }

        // The line's cells, and for each cell of each way the line's cell it is.
        let mut cells: Vec<((i32, i32), Structure, i32)> = Vec::new();
        let mut index: FnvHashMap<(usize, usize), usize> = FnvHashMap::default();
        let mut grade = f64::INFINITY;
        let mut window = usize::MAX;
        for &(w, back) in &line {
            let t = &ways[w];
            let (g, win, _) = line_class(t.way);
            grade = grade.min(g);
            window = window.min(win);
            let n = t.cells.len();
            for k in 0..n {
                let j = if back { n - 1 - k } else { k };
                // The joint cell is shared with the way before.
                if !(k == 0 && cells.last().is_some_and(|c| c.0 == t.cells[j])) {
                    cells.push((t.cells[j], t.structure, t.layer));
                }
                index.insert((w, j), cells.len() - 1);
            }
        }
        let n = cells.len();
        let groundh: Vec<f64> = cells
            .iter()
            .map(|c| ground(c.0 .0, c.0 .1) as f64)
            .collect();
        // Where the line joins one done before (a switch, a joint) it keeps that one's height. Only
        // at nodes the two share: tracks crossing at different levels don't meet.
        let mut pins: Vec<Option<f64>> = vec![None; n];
        for &(w, _) in &line {
            for (node, &c) in ways[w].way.nodes.iter().zip(&ways[w].node_cells) {
                if let Some(&h) = node_heights.get(&node.id) {
                    pins[index[&(w, c)]] = Some(h);
                }
            }
        }
        // In a station or yard every track keeps to the yard's one plane, but for the ramp down
        // into a tunnel the line leaves it.
        let mut to_structure = vec![usize::MAX; n];
        for order in [(0..n).collect::<Vec<_>>(), (0..n).rev().collect::<Vec<_>>()] {
            let mut last = None;
            for i in order {
                if cells[i].1 == Structure::Tunnel {
                    last = Some(i);
                }
                if let Some(l) = last {
                    to_structure[i] = to_structure[i].min(i.abs_diff(l));
                }
            }
        }
        // A switch onto a track that left the plane keeps that track's height, and a bridge deck
        // keeps clear of the ground: the line keeps to the plane only where it can still ramp at
        // its own grade from there to them, and from one stretch of plane to the next.
        let joint_pins = pins.clone();
        let joints: Vec<(usize, f64)> = (0..n).filter_map(|i| pins[i].map(|p| (i, p))).collect();
        let decks: Vec<(usize, f64)> = (0..n)
            .filter(|&j| cells[j].1 == Structure::Bridge)
            .map(|j| (j, groundh[j] + BRIDGE_CLEARANCE))
            .collect();
        let ramp = grade;
        let mut previous: Option<(usize, f64)> = None;
        for (i, &(c, structure, _)) in cells.iter().enumerate() {
            if structure != Structure::Ground || to_structure[i] <= YARD_RAMP {
                continue;
            }
            let Some(&h) = yard_heights.get(&c) else {
                continue;
            };
            let room = |j: usize, rise: f64| rise <= i.abs_diff(j) as f64 * ramp;
            if joints.iter().all(|&(j, p)| room(j, (p - h).abs()))
                && decks.iter().all(|&(j, low)| room(j, low - h))
                && previous.is_none_or(|(j, p)| room(j, (p - h).abs()))
            {
                pins[i] = Some(h);
                previous = Some((i, h));
            }
        }
        let mut target: Vec<f64> = vec![f64::NAN; n];
        for (i, &((x, z), structure, layer)) in cells.iter().enumerate() {
            if joint_pins[i].is_some() || structure != Structure::Ground {
                continue;
            }
            // Beside a track at about its own ground the line lies level with it; one on the
            // slope above or in the cutting below is another line's business.
            let own = groundh[i] + 1.0;
            target[i] = beside(&assigned, x, z, structure, layer)
                .filter(|y| (y - own).abs() < BESIDE_REACH)
                .unwrap_or(own);
        }
        for (i, p) in joint_pins.iter().enumerate() {
            if let Some(p) = p {
                target[i] = *p;
            }
        }
        fill_gaps(&mut target, &groundh);
        // Beside a bridge or a tunnel done before, as on a viaduct of several tracks, the line
        // runs level with it rather than straight between its own ends.
        for (i, &((x, z), structure, layer)) in cells.iter().enumerate() {
            if pins[i].is_none() && structure != Structure::Ground {
                if let Some(y) = beside(&assigned, x, z, structure, layer)
                    .filter(|y| (y - target[i]).abs() < BESIDE_REACH)
                {
                    target[i] = y;
                }
            }
        }
        let lower: Vec<f64> = cells
            .iter()
            .zip(&groundh)
            .map(|(c, g)| {
                if c.1 == Structure::Bridge {
                    g + BRIDGE_CLEARANCE
                } else {
                    f64::NEG_INFINITY
                }
            })
            .collect();
        let mut in_yard = target.clone();
        for (i, p) in pins.iter().enumerate() {
            if let Some(p) = p {
                in_yard[i] = *p;
            }
        }
        // Where the yard's plane still leaves no room for a ramp, so the line would jump, it is
        // planned as if there were no yard.
        let profile = {
            let jumps = |p: &[f64]| {
                p.windows(2)
                    .filter(|w| (w[1] - w[0]).abs() > YARD_JUMP)
                    .count()
            };
            let planned = profile(&in_yard, &pins, window, grade, &lower);
            let free = profile(&target, &joint_pins, window, grade, &lower);
            if jumps(&planned) > jumps(&free) {
                free
            } else {
                planned
            }
        };

        for (i, &((x, z), structure, layer)) in cells.iter().enumerate() {
            assigned
                .entry((x, z))
                .or_insert((profile[i], structure, layer));
        }
        for &(w, _) in &line {
            for (node, &c) in ways[w].way.nodes.iter().zip(&ways[w].node_cells) {
                node_heights
                    .entry(node.id)
                    .or_insert(profile[index[&(w, c)]]);
            }
            let ys = (0..ways[w].cells.len())
                .map(|j| profile[index[&(w, j)]].round() as i32)
                .collect();
            grades.insert(ways[w].way.id, ys);
        }
    }
    grades
}

/// The height of a line already done beside (x, z), of the same structure on the same layer.
fn beside(
    assigned: &FnvHashMap<(i32, i32), (f64, Structure, i32)>,
    x: i32,
    z: i32,
    structure: Structure,
    layer: i32,
) -> Option<f64> {
    let mut best: Option<(i32, f64)> = None;
    for dx in -BESIDE..=BESIDE {
        for dz in -BESIDE..=BESIDE {
            if let Some(&(y, s, l)) = assigned.get(&(x + dx, z + dz)) {
                let d = dx * dx + dz * dz;
                if s == structure && l == layer && best.is_none_or(|b| d < b.0) {
                    best = Some((d, y));
                }
            }
        }
    }
    best.map(|b| b.1)
}

/// Farthest another track lies from one it runs beside in a yard.
const YARD_NEAR: i32 = 8;
/// Nearest it lies: closer is the same track running on in another way.
const YARD_APART: i32 = 3;
/// Tracks side by side, the one itself counted, that make a station or a yard.
const YARD_TRACKS: usize = 3;
/// Fewest track cells a yard has; fewer are a crossover or a short siding.
const YARD_CELLS: usize = 600;
/// Cells before a tunnel a track leaves its yard's plane to ramp down.
const YARD_RAMP: usize = 48;
/// Most a line planned to a yard's plane may change height from one cell to the next.
const YARD_JUMP: f64 = 0.5;
/// Steepest a yard rises along its length.
const YARD_GRADE: f64 = 0.02;

/// The planned height of every track cell in a station or a yard: where tracks lie side by side
/// they keep to one plane, level across the tracks and rising evenly along them as the ground
/// does, so neighbouring tracks lie level with each other and step up or down together.
fn yards(ways: &[TrackWay], ground: &impl Fn(i32, i32) -> i32) -> FnvHashMap<(i32, i32), f64> {
    let bucket = |x: i32, z: i32| (x.div_euclid(YARD_NEAR), z.div_euclid(YARD_NEAR));
    let on_ground = |t: &TrackWay| t.structure == Structure::Ground;
    // Track cells by bucket: the way they belong to and where they lie.
    type Bucketed = FnvHashMap<(i32, i32), Vec<(usize, i32, i32)>>;
    let mut grid: Bucketed = FnvHashMap::default();
    for (w, t) in ways.iter().enumerate().filter(|(_, t)| on_ground(t)) {
        for &(x, z) in &t.cells {
            grid.entry(bucket(x, z)).or_default().push((w, x, z));
        }
    }
    let around = |x: i32, z: i32| {
        let (bx, bz) = bucket(x, z);
        (-1..=1)
            .flat_map(move |dx| (-1..=1).map(move |dz| (bx + dx, bz + dz)))
            .filter_map(|b| grid.get(&b))
            .flatten()
            .copied()
            .map(move |(w, qx, qz)| (w, qx, qz, (qx - x).pow(2) + (qz - z).pow(2)))
    };

    // Cells with tracks either side, then the tracks next to them too (the outer ones of a yard).
    let mut core: Vec<(i32, i32)> = Vec::new();
    let mut nearest: Vec<(usize, i32)> = Vec::new();
    for (w, t) in ways.iter().enumerate().filter(|(_, t)| on_ground(t)) {
        for &(x, z) in &t.cells {
            nearest.clear();
            for (v, _, _, d) in around(x, z) {
                if v == w {
                    continue;
                }
                match nearest.iter_mut().find(|n| n.0 == v) {
                    Some(n) => n.1 = n.1.min(d),
                    None => nearest.push((v, d)),
                }
            }
            let beside = nearest
                .iter()
                .filter(|n| (YARD_APART.pow(2)..=YARD_NEAR.pow(2)).contains(&n.1))
                .count();
            if beside + 1 >= YARD_TRACKS {
                core.push((x, z));
            }
        }
    }
    let mut yard: fnv::FnvHashSet<(i32, i32)> = fnv::FnvHashSet::default();
    for &(x, z) in &core {
        for (_, qx, qz, d) in around(x, z) {
            if d <= YARD_NEAR.pow(2) {
                yard.insert((qx, qz));
            }
        }
    }

    // Each yard, cells within reach of each other, gets its plane.
    let mut by_bucket: FnvHashMap<(i32, i32), Vec<(i32, i32)>> = FnvHashMap::default();
    for &c in &yard {
        by_bucket.entry(bucket(c.0, c.1)).or_default().push(c);
    }
    let mut heights = FnvHashMap::default();
    let mut seen: fnv::FnvHashSet<(i32, i32)> = fnv::FnvHashSet::default();
    let mut starts: Vec<(i32, i32)> = yard.iter().copied().collect();
    starts.sort_unstable();
    for start in starts {
        if !seen.insert(start) {
            continue;
        }
        let mut cells = vec![start];
        let mut k = 0;
        while k < cells.len() {
            let (x, z) = cells[k];
            k += 1;
            let (bx, bz) = bucket(x, z);
            for dx in -1..=1 {
                for dz in -1..=1 {
                    for &q in by_bucket.get(&(bx + dx, bz + dz)).into_iter().flatten() {
                        if (q.0 - x).pow(2) + (q.1 - z).pow(2) <= YARD_NEAR.pow(2) && seen.insert(q)
                        {
                            cells.push(q);
                        }
                    }
                }
            }
        }
        if cells.len() < YARD_CELLS {
            continue;
        }
        // Its length runs along the main axis of its cells.
        let n = cells.len() as f64;
        let (mx, mz) = cells.iter().fold((0.0, 0.0), |(a, b), c| {
            (a + c.0 as f64 / n, b + c.1 as f64 / n)
        });
        let (mut sxx, mut szz, mut sxz) = (0.0, 0.0, 0.0);
        for c in &cells {
            let (dx, dz) = (c.0 as f64 - mx, c.1 as f64 - mz);
            sxx += dx * dx;
            szz += dz * dz;
            sxz += dx * dz;
        }
        let angle = 0.5 * (2.0 * sxz).atan2(sxx - szz);
        let along =
            |c: (i32, i32)| (c.0 as f64 - mx) * angle.cos() + (c.1 as f64 - mz) * angle.sin();
        let ys: Vec<f64> = cells
            .iter()
            .map(|c| ground(c.0, c.1) as f64 + 1.0)
            .collect();
        let m = ys.len() as f64;
        let mean = ys.iter().sum::<f64>() / m;
        let middle = cells.iter().map(|&c| along(c)).sum::<f64>() / m;
        let (mut sty, mut stt) = (0.0, 0.0);
        for (c, y) in cells.iter().zip(&ys) {
            let t = along(*c) - middle;
            sty += t * (y - mean);
            stt += t * t;
        }
        let slope = (sty / stt.max(1e-9)).clamp(-YARD_GRADE, YARD_GRADE);
        let plane = |c: (i32, i32)| mean + slope * (along(c) - middle);
        for &c in &cells {
            heights.insert(c, plane(c));
        }
    }
    heights
}

/// Bridges and tunnels have no ground to follow: across them the line runs straight between the
/// open track either side (level from a line end).
fn fill_gaps(target: &mut [f64], ground: &[f64]) {
    let n = target.len();
    if target.iter().all(|t| t.is_nan()) {
        target.copy_from_slice(ground);
        return;
    }
    let mut i = 0;
    while i < n {
        if !target[i].is_nan() {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && target[i].is_nan() {
            i += 1;
        }
        let before = start.checked_sub(1).map(|k| target[k]);
        let after = (i < n).then(|| target[i]);
        for k in start..i {
            target[k] = match (before, after) {
                (Some(a), Some(b)) => a + (b - a) * (k + 1 - start) as f64 / (i + 1 - start) as f64,
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => ground[k],
            };
        }
    }
}

/// `target` averaged over ±`window` cells, through its `pins` exactly, no lower than `lower`
/// and never steeper than `grade` (rise over run) where the pins allow it.
pub(crate) fn profile(
    target: &[f64],
    pins: &[Option<f64>],
    window: usize,
    grade: f64,
    lower: &[f64],
) -> Vec<f64> {
    let n = target.len();
    if n == 0 {
        return Vec::new();
    }
    let last = n - 1;
    let (y0, yn) = (target[0], target[last]);
    // The line mirrored through each end beyond it keeps an even ramp even at its ends.
    let at = |j: isize| -> f64 {
        if j < 0 {
            2.0 * y0 - target[((-j) as usize).min(last)]
        } else if j as usize > last {
            2.0 * yn - target[(2 * last).saturating_sub(j as usize)]
        } else {
            target[j as usize]
        }
    };
    let w = window as isize;
    let mut z: Vec<f64> = (0..n as isize)
        .map(|i| (i - w..=i + w).map(at).sum::<f64>() / (2 * w + 1) as f64)
        .collect();
    // Through the pins: a straight correction between each pair, a flat one past the outer ones.
    let pinned: Vec<usize> = (0..n).filter(|&i| pins[i].is_some()).collect();
    if !pinned.is_empty() {
        let delta = |i: usize| pins[i].unwrap() - z[i];
        let corrections: Vec<f64> = (0..n)
            .map(|i| {
                let after = pinned.iter().position(|&p| p >= i);
                match after {
                    Some(0) => delta(pinned[0]),
                    None => delta(*pinned.last().unwrap()),
                    Some(k) => {
                        let (a, b) = (pinned[k - 1], pinned[k]);
                        let t = (i - a) as f64 / (b - a) as f64;
                        delta(a) + (delta(b) - delta(a)) * t
                    }
                }
            })
            .collect();
        for i in 0..n {
            z[i] += corrections[i];
        }
    }
    for _ in 0..4 {
        for i in 0..n {
            if let Some(p) = pins[i] {
                z[i] = p;
            } else {
                z[i] = z[i].max(lower[i]);
            }
        }
        for i in 1..n {
            if pins[i].is_none() {
                z[i] = z[i].clamp(z[i - 1] - grade, z[i - 1] + grade);
            }
        }
        for i in (0..last).rev() {
            if pins[i].is_none() {
                z[i] = z[i].clamp(z[i + 1] - grade, z[i + 1] + grade);
            }
        }
    }
    z
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ground_that_rises_and_falls_gives_an_even_line() {
        // A block up or down every six cells, about level overall.
        let ground: Vec<f64> = (0..300)
            .map(|i| 64.0 + [0.0, 1.0, 0.0, -1.0][(i / 6) % 4])
            .collect();
        let pins = vec![None; 300];
        let low = vec![f64::NEG_INFINITY; 300];
        let z = profile(&ground, &pins, 45, 0.035, &low);
        for w in z.windows(2) {
            assert!((w[1] - w[0]).abs() <= 0.035 + 1e-9);
        }
        // Its ends stay on the ground there: past them nothing is known.
        let (lo, hi) = z[45..255]
            .iter()
            .fold((f64::MAX, f64::MIN), |(a, b), &y| (a.min(y), b.max(y)));
        assert!(
            hi - lo < 0.6,
            "the line stays within half a block, not {lo}..{hi}"
        );
    }

    #[test]
    fn a_bridge_runs_straight_across_the_valley_and_above_it() {
        // Banks at 70, a valley down to 40 between cells 100 and 200.
        let ground: Vec<f64> = (0..300)
            .map(|i| if (100..200).contains(&i) { 40.0 } else { 70.0 })
            .collect();
        let mut target: Vec<f64> = ground.iter().map(|g| g + 1.0).collect();
        for t in &mut target[100..200] {
            *t = f64::NAN;
        }
        fill_gaps(&mut target, &ground);
        let lower: Vec<f64> = (0..300)
            .map(|i| {
                if (100..200).contains(&i) {
                    ground[i] + BRIDGE_CLEARANCE
                } else {
                    f64::NEG_INFINITY
                }
            })
            .collect();
        let z = profile(&target, &vec![None; 300], 60, 0.025, &lower);
        assert!(
            z[150] > 70.0 && z[150] < 72.0,
            "the deck crosses at the banks' height: {}",
            z[150]
        );
    }

    #[test]
    fn the_tracks_of_a_yard_on_a_slope_lie_level_with_each_other() {
        use crate::osm_parser::{ProcessedElement, ProcessedNode, ProcessedWay};
        // Three yard tracks five blocks apart, on ground rising a block with every block across
        // them and gently along them.
        let node = |id: u64, x: i32, z: i32| ProcessedNode {
            id,
            tags: HashMap::new(),
            x,
            z,
        };
        let tags: HashMap<String, String> = [("railway", "rail"), ("service", "yard")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let elements: Vec<ProcessedElement> = (0..3u64)
            .map(|k| {
                let z = 5 * k as i32;
                ProcessedElement::Way(ProcessedWay {
                    id: k + 1,
                    nodes: vec![node(10 * k + 1, 0, z), node(10 * k + 2, 400, z)],
                    tags: tags.clone(),
                })
            })
            .collect();
        let grades = plan(&elements, |x, z| 60 + z + x / 100);
        let ys: Vec<&Vec<i32>> = (1..=3).map(|id| &grades[&id]).collect();
        for i in 50..350 {
            assert!(
                ys[0][i] == ys[1][i] && ys[1][i] == ys[2][i],
                "cell {i}: {} {} {}",
                ys[0][i],
                ys[1][i],
                ys[2][i]
            );
        }
    }

    #[test]
    fn pins_are_kept_and_the_grade_holds_between() {
        let target = vec![64.0; 200];
        let mut pins = vec![None; 200];
        pins[0] = Some(64.0);
        pins[199] = Some(68.0);
        let z = profile(&target, &pins, 30, 0.025, &vec![f64::NEG_INFINITY; 200]);
        assert_eq!((z[0], z[199]), (64.0, 68.0));
        for w in z.windows(2) {
            assert!((w[1] - w[0]).abs() <= 0.025 + 1e-9);
        }
    }
}

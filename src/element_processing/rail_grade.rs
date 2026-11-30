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
//! the tracks of a station or a double-track line lie level with each other.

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
        let mut target: Vec<f64> = vec![f64::NAN; n];
        for (i, &((x, z), structure, layer)) in cells.iter().enumerate() {
            if pins[i].is_some() || structure != Structure::Ground {
                continue;
            }
            // Beside a track at about its own ground the line lies level with it; one on the
            // slope above or in the cutting below is another line's business.
            let own = groundh[i] + 1.0;
            target[i] = beside(&assigned, x, z, structure, layer)
                .filter(|y| (y - own).abs() < BESIDE_REACH)
                .unwrap_or(own);
        }
        for (i, p) in pins.iter().enumerate() {
            if let Some(p) = p {
                target[i] = *p;
            }
        }
        fill_gaps(&mut target, &groundh);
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
        let profile = profile(&target, &pins, window, grade, &lower);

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

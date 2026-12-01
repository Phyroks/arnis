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
//! each lies level at one whole block, stretches close together at about the same height as one
//! (either side of a throat). Their tracks keep to it wherever they can still ramp at their own
//! grade to a switch, a level crossing, a bridge or a tunnel that lies otherwise, so neighbouring
//! tracks never step against each other. Where two such heights leave too little room between
//! them, the line climbs between them evenly, steeper than its grade, rather than in a jump.
//!
//! A station mapped on storeys (OSM `level`, set across a station where `layer` often is not)
//! has a yard per storey, `STOREY_HEIGHT` apart; the storey farther from the street's, level 0,
//! moves to make the room.
//!
//! Then the lines are planned again, as often as it takes, with room for a train where tracks
//! cross on different levels: at least `CROSSING_CLEARANCE` between their rails. Of two storeys
//! the one farther from the street moves, up or down, with the yard it belongs to; otherwise a
//! tunnel, or a bridge or tunnel on a lower layer, goes down, ramping to it in time.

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
/// Least height of one track's rails over another's where they cross on different levels: a
/// train, with the upper track's bed and deck above it and a block to spare for ramps.
const CROSSING_CLEARANCE: f64 = 7.0;
/// Steepest a line ramps to pass under another track: Create's steepest track, 1 in 8.
const STEEPEST_RAMP: f64 = 0.125;
/// Cells either way of a near meeting of two tracks whose stretches tell a crossing.
const CROSS_SPAN: usize = 4;
/// Times the lines are planned again for the room their crossings need.
const CROSSING_PASSES: usize = 3;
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
    /// The storey of a station it is mapped on (OSM `level`, set across a station, unlike `layer`).
    storey: Option<f64>,
}

/// Whether `a` and `b` lie on different storeys of a station, as both are mapped.
fn storeys_apart(a: &TrackWay, b: &TrackWay) -> bool {
    matches!((a.storey, b.storey), (Some(x), Some(y)) if (x - y).abs() >= 0.5)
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
                storey: w
                    .tags
                    .get("level")
                    .and_then(|l| l.split(';').next())
                    .and_then(|l| l.trim().parse().ok()),
                cells,
                way: w,
            })
        })
        .collect();
    // Most important first, then longest.
    ways.sort_by_key(|t| (line_class(t.way).2, std::cmp::Reverse(t.cells.len())));
    let platforms = platform_zone(elements);
    let mut yard_heights = yards(&ways, &ground, &FnvHashMap::default(), &platforms);
    // Planned once, then again with the room each track crossing another on another level needs
    // there: which tracks it crosses, and at what height, is only known once all are planned.
    let mut demands = Demands::default();
    let mut grades = plan_lines(&ways, &yard_heights, &ground, &demands);
    for _ in 0..CROSSING_PASSES {
        let mut changed = false;
        for (key, (lo, hi)) in crossing_demands(&ways, &grades) {
            let entry = demands
                .entry(key)
                .or_insert((f64::NEG_INFINITY, f64::INFINITY));
            if lo > entry.0 || hi < entry.1 {
                *entry = (entry.0.max(lo), entry.1.min(hi));
                changed = true;
            }
        }
        if !changed {
            break;
        }
        // A station storey that has to rise over a track under it rises as a whole.
        let mut lifts: FnvHashMap<(i32, i32), f64> = FnvHashMap::default();
        for t in ways.iter().filter(|t| t.structure == Structure::Ground) {
            for (j, &c) in t.cells.iter().enumerate() {
                if let Some(&(lo, _)) = demands.get(&(t.way.id, j)) {
                    if lo.is_finite() {
                        let lift = lifts.entry(c).or_insert(lo);
                        *lift = lift.max(lo);
                    }
                }
            }
        }
        yard_heights = yards(&ways, &ground, &lifts, &platforms);
        grades = plan_lines(&ways, &yard_heights, &ground, &demands);
    }
    grades
}

/// The least and most height of a way's cell (way id, cell), where it crosses another track.
type Demands = FnvHashMap<(u64, usize), (f64, f64)>;

/// The room a train needs where tracks cross on different levels with too little between:
/// `CROSSING_CLEARANCE` between their rails. Of two storeys of a station the one farther from
/// the street makes the room, up or down; otherwise a bridge over a track rises, on ramps with
/// embankments, and a tunnel, or a bridge on a lower layer, under one goes down. A track on the
/// ground keeps to its station or its ground.
fn crossing_demands(ways: &[TrackWay], grades: &Grades) -> Demands {
    // The track cells on each block column: way, cell and planned height.
    type Cells = FnvHashMap<(i32, i32), Vec<(usize, usize, i32)>>;
    let mut at: Cells = FnvHashMap::default();
    for (w, t) in ways.iter().enumerate() {
        if let Some(ys) = grades.get(&t.way.id) {
            for (j, &c) in t.cells.iter().enumerate() {
                at.entry(c).or_default().push((w, j, ys[j]));
            }
        }
    }
    let nodes: Vec<fnv::FnvHashSet<u64>> = ways
        .iter()
        .map(|t| t.way.nodes.iter().map(|n| n.id).collect())
        .collect();
    let mut out = Demands::default();
    // Upper tunnels to lift, kept apart: one that passes under another track lifted towards it.
    let mut lifts: Vec<((u64, usize), f64)> = Vec::new();
    for (w, t) in ways.iter().enumerate() {
        let Some(ys) = grades.get(&t.way.id) else {
            continue;
        };
        for (j, &(x, z)) in t.cells.iter().enumerate() {
            let mine = ys[j] as f64;
            for dx in -1..=1 {
                for dz in -1..=1 {
                    for &(v, k, y) in at.get(&(x + dx, z + dz)).into_iter().flatten() {
                        // Tracks sharing a node meet there, at a switch or a joint; so do two
                        // that only come close, running into a switch on the next way: only
                        // where they cross over each other is it a crossing. A tunnel or a bridge
                        // already a level apart from a track on another layer, though, runs over
                        // or under it however they meet, even along it.
                        let o = &ways[v];
                        let stacked = o.layer != t.layer
                            && (o.structure != Structure::Ground
                                || t.structure != Structure::Ground)
                            && (y as f64 - mine).abs() >= 2.0;
                        if v == w
                            || !nodes[w].is_disjoint(&nodes[v])
                            || !(stacked || cross(&t.cells, j, &ways[v].cells, k))
                        {
                            continue;
                        }
                        // A track on the ground keeps to its station or its ground, unless it
                        // is a station's lower storey: lowered in a cutting under a bridge, it
                        // would ramp down for hundreds of blocks beside the tracks next to it.
                        if t.structure == Structure::Ground && !storeys_apart(t, o) {
                            continue;
                        }
                        // The storeys of a station tell which lies over the other best, then
                        // the layers, then a bridge over and a tunnel under the rest.
                        let over = |a: &TrackWay, b: &TrackWay| {
                            if storeys_apart(a, b) {
                                return a.storey > b.storey;
                            }
                            a.layer > b.layer
                                || (a.layer == b.layer
                                    && ((a.structure == Structure::Bridge
                                        && b.structure != Structure::Bridge)
                                        || (b.structure == Structure::Tunnel
                                            && a.structure != Structure::Tunnel)))
                        };
                        let theirs = y as f64;
                        // Of two storeys, whether this one is the one to move.
                        let moves = !storeys_apart(t, o)
                            || t.storey.unwrap().abs() >= o.storey.unwrap().abs();
                        let entry = out
                            .entry((t.way.id, j))
                            .or_insert((f64::NEG_INFINITY, f64::INFINITY));
                        // Two tunnels each give half: the lower one alone would dive twice as
                        // steeply to its stations.
                        let tunnels =
                            t.structure == Structure::Tunnel && o.structure == Structure::Tunnel;
                        if tunnels && !storeys_apart(t, o) && (over(o, t) || over(t, o)) {
                            let gap = if over(o, t) {
                                theirs - mine
                            } else {
                                mine - theirs
                            };
                            let short = (CROSSING_CLEARANCE - gap) / 2.0;
                            if short > 0.0 && over(o, t) {
                                entry.1 = entry.1.min(theirs - CROSSING_CLEARANCE);
                            } else if short > 0.0 {
                                lifts.push(((t.way.id, j), mine + short));
                            }
                        } else if over(o, t) && theirs - mine < CROSSING_CLEARANCE && moves {
                            entry.1 = entry.1.min(theirs - CROSSING_CLEARANCE);
                        } else if (storeys_apart(t, o) || t.structure != Structure::Ground)
                            && over(t, o)
                            && mine - theirs < CROSSING_CLEARANCE
                            && moves
                        {
                            entry.0 = entry.0.max(theirs + CROSSING_CLEARANCE);
                        }
                    }
                }
            }
        }
    }
    let under: fnv::FnvHashSet<u64> = out
        .iter()
        .filter(|(_, (_, hi))| hi.is_finite())
        .map(|(k, _)| k.0)
        .collect();
    for (key, lo) in lifts {
        if !under.contains(&key.0) {
            let entry = out.entry(key).or_insert((f64::NEG_INFINITY, f64::INFINITY));
            entry.0 = entry.0.max(lo);
        }
    }
    out.retain(|_, (lo, hi)| lo.is_finite() || hi.is_finite());
    out
}

/// Whether two tracks cross over each other about cell `j` of `a` and cell `k` of `b`: their
/// stretches `CROSS_SPAN` cells either way of those cut through each other, one passing from one
/// side of the other to its other side, as two tracks running together into a switch do not.
fn cross(a: &[(i32, i32)], j: usize, b: &[(i32, i32)], k: usize) -> bool {
    let span = |c: &[(i32, i32)], i: usize| {
        (
            c[i.saturating_sub(CROSS_SPAN)],
            c[(i + CROSS_SPAN).min(c.len() - 1)],
        )
    };
    let side = |o: (i32, i32), p: (i32, i32), q: (i32, i32)| {
        ((p.0 - o.0) as i64 * (q.1 - o.1) as i64 - (p.1 - o.1) as i64 * (q.0 - o.0) as i64).signum()
    };
    let ((p1, p2), (q1, q2)) = (span(a, j), span(b, k));
    side(q1, q2, p1) * side(q1, q2, p2) < 0 && side(p1, p2, q1) * side(p1, p2, q2) < 0
}

/// Plans every line of `ways` in turn, keeping to the `demands` of crossings.
fn plan_lines(
    ways: &[TrackWay],
    yard_heights: &FnvHashMap<(i32, i32), f64>,
    ground: &impl Fn(i32, i32) -> i32,
    demands: &Demands,
) -> Grades {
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
        // Where it crosses other tracks on another level, the room a train needs there.
        let mut crossing_lo = vec![f64::NEG_INFINITY; n];
        let mut crossing_hi = vec![f64::INFINITY; n];
        for &(w, _) in &line {
            for j in 0..ways[w].cells.len() {
                if let Some(&(lo, hi)) = demands.get(&(ways[w].way.id, j)) {
                    let i = index[&(w, j)];
                    crossing_lo[i] = crossing_lo[i].max(lo);
                    crossing_hi[i] = crossing_hi[i].min(hi);
                }
            }
        }
        // Where the line joins one done before (a switch, a joint) it keeps that one's height. Only
        // at nodes the two share: tracks crossing at different levels don't meet.
        let mut pins: Vec<Option<f64>> = vec![None; n];
        for &(w, _) in &line {
            for (node, &c) in ways[w].way.nodes.iter().zip(&ways[w].node_cells) {
                let i = index[&(w, c)];
                if let Some(&h) = node_heights.get(&node.id) {
                    pins[i] = Some(h);
                } else if node.tags.get("railway").map(String::as_str) == Some("level_crossing") {
                    // A level crossing lies at the road's height, on the ground.
                    pins[i] = Some(groundh[i] + 1.0);
                }
            }
        }
        // In a station or yard every track keeps to the yard's height, but for the ramp down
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
            .filter(|&j| cells[j].1 == Structure::Bridge || crossing_lo[j].is_finite())
            .map(|j| {
                let deck = if cells[j].1 == Structure::Bridge {
                    groundh[j] + BRIDGE_CLEARANCE
                } else {
                    f64::NEG_INFINITY
                };
                (j, crossing_lo[j].max(deck))
            })
            .collect();
        // Under a track it crosses, the most it may lie at.
        let tops: Vec<(usize, f64)> = (0..n)
            .filter(|&j| crossing_hi[j].is_finite())
            .map(|j| (j, crossing_hi[j]))
            .collect();
        // Into a station a line ramps at least as steeply as a yard's throat, else a main line with
        // a gentle grade could keep to its yard nowhere near a switch and stand blocks over it.
        let ramp = grade.max(YARD_THROAT_GRADE);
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
                && tops.iter().all(|&(j, top)| room(j, h - top))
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
            .zip(&crossing_lo)
            .map(|((c, g), &lo)| {
                if c.1 == Structure::Bridge {
                    lo.max(g + BRIDGE_CLEARANCE)
                } else {
                    lo
                }
            })
            .collect();
        let mut lower = lower;
        let mut upper = crossing_hi;
        // Where it runs right beside a track planned before, as into a switch, the beds overlap:
        // it lies level with that one there.
        for (i, &((x, z), structure, layer)) in cells.iter().enumerate() {
            if joint_pins[i].is_some() || crossing_lo[i].is_finite() || upper[i].is_finite() {
                continue;
            }
            if let Some(y) = touching(&assigned, x, z, structure, layer) {
                lower[i] = lower[i].max(y - TOUCH_SLACK);
                upper[i] = upper[i].min(y + TOUCH_SLACK);
            }
        }
        // Where yards at different heights, or a yard and a switch, still leave no room for a
        // ramp, so the line would jump, it leaves the yards around the jump for one; failing
        // that it is planned as if there were no yard.
        let profile = {
            let jumps = |p: &[f64]| -> Vec<usize> {
                (1..p.len())
                    .filter(|&k| (p[k] - p[k - 1]).abs() > YARD_JUMP)
                    .collect()
            };
            let mut planned = Vec::new();
            for _ in 0..YARD_REPAIRS {
                let mut in_yard = target.clone();
                for (i, p) in pins.iter().enumerate() {
                    if let Some(p) = p {
                        in_yard[i] = *p;
                    }
                }
                planned = profile(&in_yard, &pins, window, grade, &lower, &upper);
                let at = jumps(&planned);
                if at.is_empty() {
                    break;
                }
                for k in at {
                    let rise = (planned[k] - planned[k - 1]).abs();
                    let reach = (rise / grade).ceil() as usize + 2;
                    for i in k.saturating_sub(reach)..(k + reach).min(n) {
                        if joint_pins[i].is_none() {
                            pins[i] = None;
                        }
                    }
                }
            }
            let free = profile(&target, &joint_pins, window, grade, &lower, &upper);
            if jumps(&planned).len() > jumps(&free).len() {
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

/// How far a track may lie from the height of one its bed overlaps.
const TOUCH_SLACK: f64 = 0.5;

/// The height of a track of that structure planned before whose cell touches (x, z), on that layer.
fn touching(
    assigned: &FnvHashMap<(i32, i32), (f64, Structure, i32)>,
    x: i32,
    z: i32,
    structure: Structure,
    layer: i32,
) -> Option<f64> {
    (-1..=1)
        .flat_map(|dx| (-1..=1).map(move |dz| (dx, dz)))
        .filter_map(|(dx, dz)| assigned.get(&(x + dx, z + dz)))
        .find(|&&(_, s, l)| s == structure && l == layer)
        .map(|&(y, _, _)| y)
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
/// About how far apart two stretches of yard lie and are still one station (the coarse grid
/// they are matched on), in blocks.
const YARD_LINK: i32 = 32;
/// Most two stretches of yard of one station lie apart in height, in blocks.
const YARD_MERGE: f64 = 2.0;
/// Fewest track cells a yard has; fewer are a crossover or a short siding.
const YARD_CELLS: usize = 600;
/// Cells before a tunnel a track leaves its yard's plane to ramp down.
const YARD_RAMP: usize = 48;
/// Least grade a line ramps at into and out of a station or yard.
const YARD_THROAT_GRADE: f64 = 0.03;
/// Most a line planned to a yard's height may change height from one cell to the next.
const YARD_JUMP: f64 = 0.5;
/// Times a line leaves the yards around its jumps and is planned again.
const YARD_REPAIRS: usize = 6;
/// Height between two storeys of a station, rail to rail: a train with the deck over it.
const STOREY_HEIGHT: f64 = CROSSING_CLEARANCE;
/// Times the storeys of the stations are moved apart, one pair after another.
const STOREY_PASSES: usize = 4;

/// Farthest a track's middle lies from a platform it serves, in cells.
const PLATFORM_REACH: i32 = 4;

/// Cells within `PLATFORM_REACH` of a mapped platform's outline.
fn platform_zone(elements: &[ProcessedElement]) -> fnv::FnvHashSet<(i32, i32)> {
    let mut out = fnv::FnvHashSet::default();
    let platforms = elements.iter().filter_map(|e| match e {
        ProcessedElement::Way(w) if is_platform(w) => Some(w),
        _ => None,
    });
    for w in platforms {
        for (x, z) in track_cells(w).0 {
            for dx in -PLATFORM_REACH..=PLATFORM_REACH {
                for dz in -PLATFORM_REACH..=PLATFORM_REACH {
                    out.insert((x + dx, z + dz));
                }
            }
        }
    }
    out
}

/// A railway platform, not a bus stop's.
fn is_platform(w: &ProcessedWay) -> bool {
    let tag = |k: &str| w.tags.get(k).map(String::as_str);
    (tag("railway") == Some("platform") || tag("public_transport") == Some("platform"))
        && tag("highway").is_none()
        && w.nodes.len() >= 2
}

/// The planned height of every track cell in a station or a yard: where tracks lie side by side
/// they lie level at one height, so neighbouring tracks never step against each other.
/// A cell of `lifts` lifts its station to at least that height. Tracks along a platform, in
/// `platforms`, belong to their station however few run beside them: the outer track of a
/// station, a wide platform away from the next, would step against it.
fn yards(
    ways: &[TrackWay],
    ground: &impl Fn(i32, i32) -> i32,
    lifts: &FnvHashMap<(i32, i32), f64>,
    platforms: &fnv::FnvHashSet<(i32, i32)>,
) -> FnvHashMap<(i32, i32), f64> {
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

    // Tracks mapped on different storeys of a station are never one yard; one mapped on none
    // joins whichever it lies among.
    let compatible = |a: Option<f64>, b: Option<f64>| match (a, b) {
        (Some(x), Some(y)) => (x - y).abs() < 0.5,
        _ => true,
    };

    // Cells with tracks either side, then the tracks next to them too (the outer ones of a yard).
    let mut core: Vec<(usize, i32, i32)> = Vec::new();
    let mut nearest: Vec<(usize, i32)> = Vec::new();
    for (w, t) in ways.iter().enumerate().filter(|(_, t)| on_ground(t)) {
        for &(x, z) in &t.cells {
            nearest.clear();
            for (v, _, _, d) in around(x, z) {
                if v == w || !compatible(t.storey, ways[v].storey) {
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
            if beside + 1 >= YARD_TRACKS || platforms.contains(&(x, z)) {
                core.push((w, x, z));
            }
        }
    }
    // Each yard cell with the storey of its track.
    let mut yard: FnvHashMap<(i32, i32), Option<f64>> = FnvHashMap::default();
    for &(w, x, z) in &core {
        for (v, qx, qz, d) in around(x, z) {
            if d <= YARD_NEAR.pow(2) && compatible(ways[w].storey, ways[v].storey) {
                let storey = yard.entry((qx, qz)).or_insert(ways[v].storey);
                if storey.is_none() {
                    *storey = ways[v].storey;
                }
            }
        }
    }

    // Stretches of yard: cells within reach of each other, on one storey.
    let mut by_bucket: FnvHashMap<(i32, i32), Vec<(i32, i32)>> = FnvHashMap::default();
    for &c in yard.keys() {
        by_bucket.entry(bucket(c.0, c.1)).or_default().push(c);
    }
    // A stretch's cells and its storey.
    type Stretch = (Vec<(i32, i32)>, Option<f64>);
    let mut stretches: Vec<Stretch> = Vec::new();
    let mut seen: fnv::FnvHashSet<(i32, i32)> = fnv::FnvHashSet::default();
    let mut starts: Vec<(i32, i32)> = yard.keys().copied().collect();
    starts.sort_unstable();
    for start in starts {
        if !seen.insert(start) {
            continue;
        }
        let mut storey = yard[&start];
        let mut cells = vec![start];
        let mut k = 0;
        while k < cells.len() {
            let (x, z) = cells[k];
            k += 1;
            let (bx, bz) = bucket(x, z);
            for dx in -1..=1 {
                for dz in -1..=1 {
                    for &q in by_bucket.get(&(bx + dx, bz + dz)).into_iter().flatten() {
                        if (q.0 - x).pow(2) + (q.1 - z).pow(2) > YARD_NEAR.pow(2)
                            || seen.contains(&q)
                            || !compatible(storey, yard[&q])
                        {
                            continue;
                        }
                        seen.insert(q);
                        storey = storey.or(yard[&q]);
                        cells.push(q);
                    }
                }
            }
        }
        if cells.len() >= YARD_CELLS {
            stretches.push((cells, storey));
        }
    }

    // Stretches close to each other at about the same height, on one storey, are one station, as
    // either side of its throat: one height for all of them, so no step is left where they meet.
    let mut sums: Vec<(f64, f64, Option<f64>)> = stretches
        .iter()
        .map(|(cells, storey)| {
            let sum = cells
                .iter()
                .map(|c| ground(c.0, c.1) as f64 + 1.0)
                .sum::<f64>();
            (sum, cells.len() as f64, *storey)
        })
        .collect();
    let mut parent: Vec<usize> = (0..stretches.len()).collect();
    fn root(parent: &mut [usize], mut k: usize) -> usize {
        while parent[k] != k {
            parent[k] = parent[parent[k]];
            k = parent[k];
        }
        k
    }
    let mut coarse: FnvHashMap<(i32, i32), Vec<usize>> = FnvHashMap::default();
    for (k, (cells, _)) in stretches.iter().enumerate() {
        for c in cells {
            let near = coarse
                .entry((c.0.div_euclid(YARD_LINK), c.1.div_euclid(YARD_LINK)))
                .or_default();
            if near.last() != Some(&k) && !near.contains(&k) {
                near.push(k);
            }
        }
    }
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (&(bx, bz), here) in &coarse {
        for dx in -1..=1 {
            for dz in -1..=1 {
                for &b in coarse.get(&(bx + dx, bz + dz)).into_iter().flatten() {
                    for &a in here {
                        if a < b {
                            pairs.push((a, b));
                        }
                    }
                }
            }
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    for &(a, b) in &pairs {
        let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
        let mean = |k: usize| sums[k].0 / sums[k].1;
        if ra != rb
            && compatible(sums[ra].2, sums[rb].2)
            && (mean(ra) - mean(rb)).abs() <= YARD_MERGE
        {
            parent[rb] = ra;
            sums[ra] = (
                sums[ra].0 + sums[rb].0,
                sums[ra].1 + sums[rb].1,
                sums[ra].2.or(sums[rb].2),
            );
        }
    }

    // Each station lies level at a whole block: a height between two would round up on one
    // track and down on the next.
    let mut level: Vec<f64> = (0..stretches.len())
        .map(|k| (sums[k].0 / sums[k].1).round())
        .collect();
    for (k, (cells, _)) in stretches.iter().enumerate() {
        let r = root(&mut parent, k);
        for c in cells {
            if let Some(&lift) = lifts.get(c) {
                level[r] = level[r].max(lift.ceil());
            }
        }
    }
    // Storeys of one station a storey's height apart: the one farther from the street moves, so
    // the street level keeps to its ground and the one over it, or under it, makes room.
    for _ in 0..STOREY_PASSES {
        let mut moved = false;
        for &(a, b) in &pairs {
            let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
            let (Some(sa), Some(sb)) = (sums[ra].2, sums[rb].2) else {
                continue;
            };
            if ra == rb || (sa - sb).abs() < 0.5 {
                continue;
            }
            let (up, down, su, sd) = if sa > sb {
                (ra, rb, sa, sb)
            } else {
                (rb, ra, sb, sa)
            };
            let room = STOREY_HEIGHT * (su - sd).round().max(1.0);
            if level[up] - level[down] >= room {
                continue;
            }
            if su.abs() >= sd.abs() {
                level[up] = level[down] + room;
            } else {
                level[down] = level[up] - room;
            }
            moved = true;
        }
        if !moved {
            break;
        }
    }
    let mut heights = FnvHashMap::default();
    for (k, (cells, _)) in stretches.iter().enumerate() {
        let r = root(&mut parent, k);
        for &c in cells {
            heights.insert(c, level[r]);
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

/// `target` averaged over ±`window` cells, through its `pins` exactly, no lower than `lower`,
/// no higher than `upper` and never steeper than `grade` (rise over run) where the pins allow
/// it.
pub(crate) fn profile(
    target: &[f64],
    pins: &[Option<f64>],
    window: usize,
    grade: f64,
    lower: &[f64],
    upper: &[f64],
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
    // The grade into each cell: between two pins too far apart in height for it, as steep as it
    // takes to climb evenly from one to the other rather than in a jump at either.
    let mut rise = vec![grade; n];
    for pair in pinned.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let needed = (pins[b].unwrap() - pins[a].unwrap()).abs() / (b - a) as f64;
        for r in &mut rise[a + 1..=b] {
            *r = r.max(needed);
        }
    }
    // Likewise between a pin and where the line has to pass under or over another track, and
    // between passing over one track and under another, as steep as that takes up to the
    // steepest ramp Create lays.
    let bounded: Vec<usize> = (0..n)
        .filter(|&b| upper[b].is_finite() || lower[b].is_finite())
        .collect();
    let top = |i: usize| pins[i].unwrap_or(upper[i]);
    let bottom = |i: usize| pins[i].unwrap_or(lower[i]);
    for &b in &bounded {
        for &a in pinned.iter().chain(&bounded) {
            if a == b {
                continue;
            }
            // Over a track at b and no higher than a, or under one at b and no lower than a.
            let drop = (lower[b] - top(a)).max(bottom(a) - upper[b]);
            if !drop.is_finite() || drop <= 0.0 {
                continue;
            }
            let needed = (drop / a.abs_diff(b) as f64).min(STEEPEST_RAMP);
            if needed <= grade {
                continue;
            }
            let (from, to) = (a.min(b), a.max(b));
            for r in &mut rise[from + 1..=to] {
                *r = r.max(needed);
            }
        }
    }
    // Within reach of every pin and every bound at the grade, so the passes below can hold it
    // between them: far from that, as the average can lie next to a pin or under a deck, they
    // would leave a jump there; this way the line ramps to them in time.
    let mut hi = upper.to_vec();
    let mut lo = lower.to_vec();
    for i in 0..n {
        if let Some(p) = pins[i] {
            (hi[i], lo[i]) = (p, p);
        } else if i > 0 {
            hi[i] = hi[i].min(hi[i - 1] + rise[i]);
            lo[i] = lo[i].max(lo[i - 1] - rise[i]);
        }
    }
    for i in (0..last).rev() {
        if pins[i].is_none() {
            hi[i] = hi[i].min(hi[i + 1] + rise[i + 1]);
            lo[i] = lo[i].max(lo[i + 1] - rise[i + 1]);
        }
    }
    let within = |i: usize, y: f64| y.clamp(lo[i].min(hi[i]), hi[i].max(lo[i]));
    for (i, y) in z.iter_mut().enumerate() {
        *y = within(i, *y);
    }
    for _ in 0..4 {
        for i in 0..n {
            if let Some(p) = pins[i] {
                z[i] = p;
            } else {
                z[i] = within(i, z[i]);
            }
        }
        for i in 1..n {
            if pins[i].is_none() {
                z[i] = z[i].clamp(z[i - 1] - rise[i], z[i - 1] + rise[i]);
            }
        }
        for i in (0..last).rev() {
            if pins[i].is_none() {
                z[i] = z[i].clamp(z[i + 1] - rise[i + 1], z[i + 1] + rise[i + 1]);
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
        let z = profile(&ground, &pins, 45, 0.035, &low, &vec![f64::INFINITY; 300]);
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
        let z = profile(
            &target,
            &vec![None; 300],
            60,
            0.025,
            &lower,
            &vec![f64::INFINITY; 300],
        );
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
    fn a_tunnel_under_a_track_leaves_room_for_a_train() {
        use crate::osm_parser::{ProcessedElement, ProcessedNode, ProcessedWay};
        let node = |id: u64, x: i32, z: i32| ProcessedNode {
            id,
            tags: HashMap::new(),
            x,
            z,
        };
        let way = |id: u64, nodes: Vec<ProcessedNode>, extra: &[(&str, &str)]| {
            let tags = [("railway", "rail")]
                .iter()
                .chain(extra)
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            ProcessedElement::Way(ProcessedWay { id, nodes, tags })
        };
        // A line along x on level ground, and across it a tunnel between two open stretches.
        let elements = vec![
            way(1, vec![node(1, 0, 300), node(2, 600, 300)], &[]),
            way(2, vec![node(11, 300, 0), node(12, 300, 200)], &[]),
            way(
                3,
                vec![node(12, 300, 200), node(13, 300, 400)],
                &[("tunnel", "yes"), ("layer", "-1")],
            ),
            way(4, vec![node(13, 300, 400), node(14, 300, 600)], &[]),
        ];
        let grades = plan(&elements, |_, _| 64);
        let over = grades[&1][300];
        let (cells, _) = track_cells(match &elements[2] {
            ProcessedElement::Way(w) => w,
            _ => unreachable!(),
        });
        let under = cells
            .iter()
            .position(|&(x, z)| x == 300 && z == 300)
            .map(|j| grades[&3][j])
            .unwrap();
        assert!(
            over - under >= CROSSING_CLEARANCE as i32,
            "a train fits under: rails at {over} over {under}"
        );
    }

    #[test]
    fn a_tunnel_along_under_a_track_leaves_room_for_a_train() {
        use crate::osm_parser::{ProcessedElement, ProcessedNode, ProcessedWay};
        let node = |id: u64, x: i32, z: i32| ProcessedNode {
            id,
            tags: HashMap::new(),
            x,
            z,
        };
        let way = |id: u64, nodes: Vec<ProcessedNode>, extra: &[(&str, &str)]| {
            let tags = [("railway", "rail")]
                .iter()
                .chain(extra)
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            ProcessedElement::Way(ProcessedWay { id, nodes, tags })
        };
        // A line along x over a low hill, and a tunnel through the hill right under it for a
        // stretch, never crossing it.
        let elements = vec![
            way(1, vec![node(1, 0, 300), node(2, 800, 300)], &[]),
            way(2, vec![node(11, 0, 360), node(12, 150, 360)], &[]),
            way(
                3,
                vec![
                    node(12, 150, 360),
                    node(13, 300, 301),
                    node(14, 500, 301),
                    node(15, 650, 360),
                ],
                &[("tunnel", "yes"), ("layer", "-1")],
            ),
            way(4, vec![node(15, 650, 360), node(16, 800, 360)], &[]),
        ];
        let grades = plan(
            &elements,
            |x, _| if (200..600).contains(&x) { 68 } else { 64 },
        );
        let (cells, _) = track_cells(match &elements[2] {
            ProcessedElement::Way(w) => w,
            _ => unreachable!(),
        });
        for (j, &(x, z)) in cells.iter().enumerate() {
            if z == 301 && (350..450).contains(&x) {
                let (over, under) = (grades[&1][x as usize], grades[&3][j]);
                assert!(
                    over - under >= CROSSING_CLEARANCE as i32,
                    "a train fits under at {x}: rails at {over} over {under}"
                );
            }
        }
    }

    #[test]
    fn the_upper_storey_of_a_station_rises_over_the_lower() {
        use crate::osm_parser::{ProcessedElement, ProcessedNode, ProcessedWay};
        let node = |id: u64, x: i32, z: i32| ProcessedNode {
            id,
            tags: HashMap::new(),
            x,
            z,
        };
        let way = |id: u64, nodes: Vec<ProcessedNode>, extra: &[(&str, &str)]| {
            let tags = [("railway", "rail")]
                .iter()
                .chain(extra)
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            ProcessedElement::Way(ProcessedWay { id, nodes, tags })
        };
        // Three upper platform tracks along x on level 1, and the lower station's track crossing
        // under them on level 0, mapped as a tunnel there, all on level ground: as at Köln
        // Messe/Deutz. The lower storey is the street's and stays on the ground.
        let mut elements: Vec<ProcessedElement> = (0..3u64)
            .map(|k| {
                let z = 290 + 5 * k as i32;
                way(
                    k + 1,
                    vec![node(10 * k + 1, 0, z), node(10 * k + 2, 600, z)],
                    &[("level", "1")],
                )
            })
            .collect();
        elements.push(way(
            11,
            vec![node(101, 300, 0), node(102, 300, 200)],
            &[("level", "0")],
        ));
        elements.push(way(
            12,
            vec![node(102, 300, 200), node(103, 300, 400)],
            &[("level", "0"), ("tunnel", "yes"), ("layer", "-1")],
        ));
        elements.push(way(
            13,
            vec![node(103, 300, 400), node(104, 300, 600)],
            &[("level", "0")],
        ));
        let grades = plan(&elements, |_, _| 64);
        let (cells, _) = track_cells(match &elements[4] {
            ProcessedElement::Way(w) => w,
            _ => unreachable!(),
        });
        let under = cells
            .iter()
            .position(|&(x, z)| x == 300 && z == 295)
            .map(|j| grades[&12][j])
            .unwrap();
        let over = grades[&2][300];
        assert!(
            over - under >= CROSSING_CLEARANCE as i32,
            "a train fits under the upper storey: rails at {over} over {under}"
        );
        assert!(
            under >= 60,
            "the lower storey keeps near its ground: {under}"
        );
    }

    #[test]
    fn pins_too_far_apart_in_height_are_climbed_evenly_not_jumped() {
        // Seven blocks over 100 cells is more than the grade allows.
        let mut pins = vec![None; 300];
        pins[50] = Some(64.0);
        pins[150] = Some(57.0);
        let target = vec![60.0; 300];
        let z = profile(
            &target,
            &pins,
            40,
            0.02,
            &vec![f64::NEG_INFINITY; 300],
            &vec![f64::INFINITY; 300],
        );
        assert_eq!((z[50], z[150]), (64.0, 57.0));
        for w in z.windows(2) {
            assert!((w[1] - w[0]).abs() <= 0.07 + 1e-9, "{} to {}", w[0], w[1]);
        }
    }

    #[test]
    fn a_bridge_between_pins_climbs_as_steeply_as_it_takes_to_pass_over_a_track() {
        // Pinned 20 cells either side of a track it must pass 6 blocks over: steeper than the grade.
        let mut pins = vec![None; 100];
        pins[30] = Some(64.0);
        pins[70] = Some(64.0);
        let mut lower = vec![f64::NEG_INFINITY; 100];
        for l in &mut lower[48..=52] {
            *l = 66.0;
        }
        let z = profile(
            &vec![64.0; 100],
            &pins,
            10,
            0.02,
            &lower,
            &vec![f64::INFINITY; 100],
        );
        assert!(
            z[48..=52].iter().all(|&y| y >= 66.0 - 1e-9),
            "{:?}",
            &z[44..57]
        );
        for w in z.windows(2) {
            assert!((w[1] - w[0]).abs() <= STEEPEST_RAMP + 1e-9);
        }
    }

    #[test]
    fn pins_are_kept_and_the_grade_holds_between() {
        let target = vec![64.0; 200];
        let mut pins = vec![None; 200];
        pins[0] = Some(64.0);
        pins[199] = Some(68.0);
        let z = profile(
            &target,
            &pins,
            30,
            0.025,
            &vec![f64::NEG_INFINITY; 200],
            &vec![f64::INFINITY; 200],
        );
        assert_eq!((z[0], z[199]), (64.0, 68.0));
        for w in z.windows(2) {
            assert!((w[1] - w[0]).abs() <= 0.025 + 1e-9);
        }
    }
}

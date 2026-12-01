//! From a survey to a network: where stations stand, which line joins them, and everything
//! that is built for it.

use crate::geom::{tangents, V2};
use crate::line::{self, Kind, Profile};
use crate::net::{tags, Net, TRACK_SPACING};
use crate::route;
use crate::station::{self, Port};
use crate::survey::Survey;
use crate::works::{self, Works};

/// The lattice stations stand on and lines are routed over, in blocks.
const CELL: i32 = 16;
/// Steepest gradient of a line.
const GRADE: f64 = 0.03;
/// Radius of a line's curves where there is room, in blocks.
const RADIUS: f64 = 160.0;
/// How far a line looks either way to even out the ground under it.
const WINDOW: usize = 48;
/// Blocks between block signals on the open line.
const BLOCK: f64 = 256.0;
/// Blocks between the points of a track as written.
const POINT_SPACING: usize = 4;
/// The strip of ground a station is looked for on: half its length and half its width.
const SITE_LENGTH: i32 = 144;
const SITE_WIDTH: i32 = 32;
/// Most the ground may rise and fall across a station's site; the rest is cut and filled.
const SITE_RELIEF: i32 = 20;
/// How far a station keeps from the edge of the surveyed area.
const MARGIN: f64 = 420.0;

const NAMES: [&str; 12] = [
    "Neustadt", "Steinbach", "Waldheim", "Lindenau", "Rosenthal", "Eichfeld", "Hohenberg", "Altenau", "Birkenfeld",
    "Kirchberg", "Talheim", "Seedorf",
];

pub struct Options {
    pub stations: usize,
    /// Least distance between two stations.
    pub spacing: f64,
}

pub struct Summary {
    pub stations: Vec<(String, i32, i32, i32)>,
    /// Per line: length, bridges as (blocks, count), tunnels as (blocks, count).
    pub lines: Vec<(usize, (usize, usize), (usize, usize))>,
    /// Bridges (true) and tunnels: length, middle, and both ends as (x, z).
    pub structures: Vec<(bool, usize, (i32, i32, i32), [(i32, i32); 2])>,
}

struct Site {
    at: V2,
    /// The axis the site's strip of level ground lies along.
    along: V2,
    h: i32,
    relief: i32,
}

/// The flattest dry places for stations, at least `spacing` apart and close enough in height
/// for a line between any two.
fn sites(s: &Survey, o: &Options) -> Vec<Site> {
    let mut all = Vec::new();
    let first = |min: i32| (min as f64 + MARGIN).div_euclid(32.0) as i32 * 32 + 32;
    let mut z = first(s.min_z);
    while s.contains(s.min_x as f64 + MARGIN, z as f64, MARGIN) {
        let mut x = first(s.min_x);
        while s.contains(x as f64, z as f64, MARGIN) {
            // A station is a long strip; it may lie along either axis.
            for along in [V2::new(1.0, 0.0), V2::new(0.0, 1.0)] {
                let across = along.right();
                let (mut lo, mut hi, mut sum, mut n, mut wet) = (f64::MAX, f64::MIN, 0.0, 0, false);
                for u in (-SITE_LENGTH..=SITE_LENGTH).step_by(16) {
                    for v in (-SITE_WIDTH..=SITE_WIDTH).step_by(16) {
                        let p = V2::new(x as f64, z as f64).add(along.scale(u as f64)).add(across.scale(v as f64));
                        let g = s.ground(p.x, p.z);
                        wet |= s.water(p.x, p.z);
                        lo = lo.min(g);
                        hi = hi.max(g);
                        sum += g;
                        n += 1;
                    }
                }
                if !wet && (hi - lo) as i32 <= SITE_RELIEF {
                    let at = V2::new(x as f64, z as f64);
                    all.push(Site { at, along, h: (sum / n as f64).round() as i32, relief: (hi - lo) as i32 });
                }
            }
            x += 32;
        }
        z += 32;
    }
    all.sort_by(|a, b| a.relief.cmp(&b.relief).then(a.at.x.total_cmp(&b.at.x)).then(a.at.z.total_cmp(&b.at.z)));
    let mut chosen: Vec<Site> = Vec::new();
    for site in all {
        let fits = chosen.iter().all(|c| {
            let d = c.at.sub(site.at).len();
            d >= o.spacing && ((c.h - site.h).abs() as f64) <= 0.5 * GRADE * (d - 500.0)
        });
        if fits {
            chosen.push(site);
            if chosen.len() == o.stations {
                break;
            }
        }
    }
    chosen
}

/// The stations in the order one line passes them: along the longest way across them, then
/// with stretches of it turned around as long as that shortens the line, so it does not double
/// back and cross itself.
fn chain(sites: Vec<Site>) -> Vec<Site> {
    let mut sites = across(sites);
    let leg = |s: &[Site], i: usize, j: usize| if j < s.len() { s[i].at.sub(s[j].at).len() } else { 0.0 };
    let mut shorter = true;
    while shorter {
        shorter = false;
        for a in 0..sites.len() {
            for b in a + 1..sites.len() {
                // Turning a..=b around changes the legs into a and out of b.
                let before = if a > 0 { leg(&sites, a - 1, a) } else { 0.0 } + leg(&sites, b, b + 1);
                let after = if a > 0 { leg(&sites, a - 1, b) } else { 0.0 } + leg(&sites, a, b + 1);
                if after + 1e-6 < before {
                    sites[a..=b].reverse();
                    shorter = true;
                }
            }
        }
    }
    sites
}

fn across(mut sites: Vec<Site>) -> Vec<Site> {
    let mut far = (0, 0, -1.0);
    for i in 0..sites.len() {
        for j in i + 1..sites.len() {
            let d = sites[i].at.sub(sites[j].at).len();
            if d > far.2 {
                far = (i, j, d);
            }
        }
    }
    let (from, dir) = (sites[far.0].at, sites[far.1].at.sub(sites[far.0].at).norm());
    sites.sort_by(|a, b| a.at.sub(from).dot(dir).total_cmp(&b.at.sub(from).dot(dir)));
    sites
}

/// `axis`, turned to point the way `dir` goes.
fn facing(axis: V2, dir: V2) -> V2 {
    if axis.dot(dir) < 0.0 {
        axis.scale(-1.0)
    } else {
        axis
    }
}

fn snap(p: V2) -> V2 {
    let c = CELL as f64;
    V2::new((p.x / c).round() * c, (p.z / c).round() * c)
}

/// The two tracks of a line along `pts`, from one station's port to the next one's, with
/// block signals.
fn tracks(net: &mut Net, pts: &[V2], prof: &Profile, from: &Port, to: &Port, line_ref: &str) {
    let n = pts.len();
    let tan = tangents(pts);
    for forward in [true, false] {
        // The track on the right of each direction of travel.
        let side = if forward { 1.0 } else { -1.0 };
        let point = |i: usize| {
            let p = pts[i].add(tan[i].right().scale(side * TRACK_SPACING / 2.0));
            [p.x, prof.y[i], p.z]
        };
        // One track from station to station, over its bridges and through its tunnels: a joint
        // on a gradient would get an anchor off the track's height, and a kink with it.
        let mut order: Vec<usize> = (0..n).step_by(POINT_SPACING).collect();
        if *order.last().unwrap() != n - 1 {
            order.push(n - 1);
        }
        if !forward {
            order.reverse();
        }
        let (start, end) = if forward { (from.out_id, to.in_id) } else { (to.out_id, from.in_id) };
        let course = order.iter().map(|&i| point(i)).collect();
        let track = net.track(tags(&[("railway", "rail"), ("usage", "main"), ("ref", line_ref)]), course, start, end);
        // Block signals by distance travelled, short of the station ahead, which has its own.
        let mut travelled = BLOCK;
        while travelled < n as f64 - BLOCK / 2.0 {
            let i = if forward { travelled as usize } else { n - 1 - travelled as usize };
            net.signal(track, point(i), false, "block", &format!("{line_ref}-{}", (travelled / BLOCK) as u32));
            travelled += BLOCK;
        }
    }
}

pub fn plan(s: &Survey, o: &Options) -> Result<(Net, Works, Summary), String> {
    let found = sites(s, o);
    if found.len() < 2 {
        return Err(format!(
            "found only {} place(s) level and dry enough for a station; survey a wider area or lower the spacing",
            found.len()
        ));
    }
    let found = chain(found);
    let last = found.len() - 1;
    let mut net = Net::default();
    let mut w = Works::default();
    let mut summary = Summary { stations: Vec::new(), lines: Vec::new(), structures: Vec::new() };

    // Stations first: each along its site, facing the way its line passes.
    let mut ports: Vec<(Option<Port>, Option<Port>)> = Vec::new();
    let mut boxes = Vec::new();
    for (i, site) in found.iter().enumerate() {
        let along = facing(site.along, found[(i + 1).min(last)].at.sub(found[i.saturating_sub(1)].at));
        let name = if i == 0 || i == last { format!("{} Hbf", NAMES[i % NAMES.len()]) } else { NAMES[i % NAMES.len()].to_string() };
        if i == 0 || i == last {
            // The buffers behind the site's middle, the platforms on it; the way out faces the line.
            let out = if i == 0 { along } else { along.scale(-1.0) };
            let at = snap(site.at.sub(out.scale(station::TERMINUS_PORT / 2.0)));
            boxes.push(station::footprint(at, out, true));
            let port = station::terminus(&mut net, &mut w, at, out, site.h, &name);
            ports.push(if i == 0 { (None, Some(port)) } else { (Some(port), None) });
        } else {
            boxes.push(station::footprint(site.at, along, false));
            let (back, front) = station::through(&mut net, &mut w, site.at, along, site.h, &name);
            ports.push((Some(back), Some(front)));
        }
        summary.stations.push((name, site.at.x as i32, site.h, site.at.z as i32));
    }

    // Straights between two bends long enough for both to take the full radius.
    let min_run = (0.4 * RADIUS / CELL as f64).ceil() as u32;
    let cfg = route::Cfg { cell: CELL, min_run, grade: GRADE, structure_cost: 4.0, water_cost: 3.0 };
    for i in 0..last {
        let from = ports[i].1.as_ref().unwrap();
        let to = ports[i + 1].0.as_ref().unwrap();
        let inside = |x: f64, z: f64| {
            !s.contains(x, z, 64.0) || boxes.iter().any(|b| x > b[0] && z > b[1] && x < b[2] && z < b[3])
        };
        let lattice = |p: V2| (p.x as i32, p.z as i32);
        let path = route::route(
            s,
            lattice(from.pos),
            route::heading(from.dir),
            lattice(to.pos),
            route::heading(to.dir.scale(-1.0)),
            &cfg,
            &inside,
        )
        .ok_or_else(|| format!("no way for a line from {} to {}", summary.stations[i].0, summary.stations[i + 1].0))?;
        let pts = line::centreline(&path, RADIUS);
        let prof = line::profile(s, &pts, from.h as f64, to.h as f64, GRADE, WINDOW)
            .map_err(|e| format!("{} to {}: {e}", summary.stations[i].0, summary.stations[i + 1].0))?;
        works::line(&mut w, &pts, &prof);
        tracks(&mut net, &pts, &prof, from, to, &format!("{}", 1000 + i));
        let count = |kind: Kind| {
            let runs: Vec<_> = prof.runs().into_iter().filter(|r| r.2 == kind).collect();
            (runs.iter().map(|r| r.1 - r.0 + 1).sum::<usize>(), runs.len())
        };
        summary.lines.push((pts.len(), count(Kind::Bridge), count(Kind::Tunnel)));
        for (a, b, kind) in prof.runs() {
            if kind != Kind::Open {
                let mid = (a + b) / 2;
                let at = (pts[mid].x as i32, prof.y[mid] as i32, pts[mid].z as i32);
                let ends = [a, b].map(|i| (pts[i].x as i32, pts[i].z as i32));
                summary.structures.push((kind == Kind::Bridge, b - a + 1, at, ends));
            }
        }
    }
    Ok((net, w, summary))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn demo() -> (Net, Works, Summary) {
        plan(&Survey::synthetic(4096, 8), &Options { stations: 3, spacing: 900.0 }).expect("a network")
    }

    #[test]
    fn three_stations_are_joined_by_two_lines() {
        let (net, works, summary) = demo();
        assert_eq!(summary.stations.len(), 3);
        assert_eq!(summary.lines.len(), 2);
        assert_eq!(net.stations.len(), 3);
        assert!(works.len() > 10_000);
    }

    #[test]
    fn every_track_joins_the_network_at_both_ends_or_ends_at_a_buffer() {
        let (net, _, _) = demo();
        let mut uses: HashMap<u64, usize> = HashMap::new();
        for t in &net.tracks {
            for (id, _) in &t.nodes {
                *uses.entry(*id).or_default() += 1;
            }
        }
        let mut dead_ends = 0;
        for t in &net.tracks {
            for (id, _) in [t.nodes[0], t.nodes[1]] {
                if uses[&id] == 1 {
                    dead_ends += 1;
                }
            }
        }
        // Four buffers and two stabling tracks at each terminus.
        assert_eq!(dead_ends, 12);
    }

    #[test]
    fn shared_nodes_lie_at_one_place_on_every_track() {
        let (net, _, _) = demo();
        let mut seen: HashMap<u64, [i32; 3]> = HashMap::new();
        for t in &net.tracks {
            for (id, p) in &t.nodes {
                let cell = [crate::geom::block(p[0]), crate::geom::block(p[1]), crate::geom::block(p[2])];
                let first = *seen.entry(*id).or_insert(cell);
                assert_eq!(first, cell, "node {id} of track {}", t.id);
            }
        }
    }

    #[test]
    fn tracks_never_climb_steeper_than_the_line_allows() {
        let (net, _, _) = demo();
        for t in &net.tracks {
            for w in t.pts.windows(2) {
                let run = (w[1][0] - w[0][0]).hypot(w[1][2] - w[0][2]);
                // The inner track of a curve is a little shorter than the line's middle, so a little steeper.
                assert!((w[1][1] - w[0][1]).abs() <= 1.1 * GRADE * run + 1e-6, "track {}", t.id);
            }
        }
    }
}

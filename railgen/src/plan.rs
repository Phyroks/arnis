//! From a survey to a network: where stations stand, which line joins them, and everything
//! that is built for it.

use crate::geom::{tangents, V2};
use crate::line::{self, Kind, Profile};
use crate::net::{tags, Net, Role, Signal, System, TRACK_SPACING};
use crate::route;
use crate::station::{self, Port};
use crate::survey::Survey;
use crate::works::{self, Works};

/// The lattice stations stand on and lines are routed over, in blocks.
const CELL: i32 = 16;
/// Steepest gradient of a line.
const GRADE: f64 = 0.03;
/// Radius of a line's curves where there is room, in blocks. Measured on German lines
/// (OpenStreetMap, 2026-12): an old main line bends no tighter than about 1 km, a high-speed
/// line no tighter than about 4 km; the map is built at about a quarter of that.
const RADIUS: f64 = 240.0;
/// How far a line looks either way to even out the ground under it.
const WINDOW: usize = 48;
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
    /// Per line: what it joins, length, bridges as (blocks, count), tunnels as (blocks, count).
    pub lines: Vec<(String, usize, (usize, usize), (usize, usize))>,
    /// What the plan had to leave out, and why.
    pub notes: Vec<String>,
    /// Bridges (true) and tunnels: length, middle, and both ends as (x, z).
    pub structures: Vec<(bool, usize, (i32, i32, i32), [(i32, i32); 2])>,
}

#[derive(Clone)]
struct Site {
    name: &'static str,
    at: V2,
    /// The axis the site's strip of level ground lies along.
    along: V2,
    h: i32,
    relief: i32,
}

/// The strip of ground along `along` through `at` as a station's site, if it is dry and level
/// enough.
fn strip(s: &Survey, at: V2, along: V2) -> Option<Site> {
    let across = along.right();
    let (mut lo, mut hi, mut sum, mut n) = (f64::MAX, f64::MIN, 0.0, 0);
    for u in (-SITE_LENGTH..=SITE_LENGTH).step_by(16) {
        for v in (-SITE_WIDTH..=SITE_WIDTH).step_by(16) {
            let p = at.add(along.scale(u as f64)).add(across.scale(v as f64));
            if !s.contains(p.x, p.z, 0.0) || s.water(p.x, p.z) {
                return None;
            }
            let g = s.ground(p.x, p.z);
            lo = lo.min(g);
            hi = hi.max(g);
            sum += g;
            n += 1;
        }
    }
    let relief = (hi - lo) as i32;
    (relief <= SITE_RELIEF).then(|| Site { name: "", at, along, h: (sum / n as f64).round() as i32, relief })
}

/// The site turned the way the line passes it, where the ground allows that as well: a line
/// that meets a station across its tracks has to loop around to enter it.
fn turned(s: &Survey, site: Site, dir: V2) -> Site {
    let across = site.along.right();
    if dir.dot(across).abs() <= dir.dot(site.along).abs() {
        return site;
    }
    match strip(s, site.at, V2::new(across.x.abs(), across.z.abs())) {
        // Its height stays: the stations were chosen to be within a gradient's reach of each other.
        Some(other) => Site { h: site.h, name: site.name, ..other },
        None => site,
    }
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
                all.extend(strip(s, V2::new(x as f64, z as f64), along));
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
/// block and distant signals.
fn tracks(net: &mut Net, pts: &[V2], prof: &Profile, from: &Port, to: &Port, line_ref: &str, class: &Class) {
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
        // Main signals by distance travelled: block signals, then the entry signal of the station
        // ahead, which stands a little inside it.
        let entry = n as f64 + station::ENTRY_INSIDE;
        let mains: Vec<f64> =
            (1..).map(|k| k as f64 * class.block).take_while(|&d| d < n as f64 - class.block / 2.0).collect();
        let at = |d: f64| {
            let i = (d as usize).min(n - 1);
            point(if forward { i } else { n - 1 - i })
        };
        // Numbered as block signals are: odd one way, even the other.
        let number = |k: usize| format!("{}", 2 * k + if forward { 1 } else { 2 });
        let mut before = 0.0;
        for (k, &d) in mains.iter().chain([&entry]).enumerate() {
            let block = k < mains.len();
            if block {
                // A signal announces the next one when that stands within braking distance.
                let next = mains.get(k + 1).copied().unwrap_or(entry);
                let role = if next - d <= class.braking + 1.0 { Role::Combined("block") } else { Role::Main("block") };
                net.signal(track, at(d), false, Signal::new(class.system, role, &number(k)));
            }
            // Otherwise a distant signal of its own does, a braking distance before.
            if d - before > class.braking + 1.0 && d - class.braking > 16.0 {
                let name = if block { format!("V{}", number(k)) } else { "Va".to_string() };
                net.signal(track, at(d - class.braking), false, Signal::new(class.system, Role::Distant, &name));
            }
            before = d;
        }
    }
}

/// What sets one kind of line apart from another.
struct Class {
    radius: f64,
    grade: f64,
    /// How far the line looks either way to even out the ground under it.
    window: usize,
    /// What bridges, tunnels and water cost the route, against open line on level ground.
    structure_cost: f64,
    water_cost: f64,
    /// Whether the line has noise barriers where it passes a station's town.
    barriers: bool,
    system: System,
    /// Blocks between block signals, and from a distant signal to its main signal.
    block: f64,
    braking: f64,
}

/// The line from station to station: it follows the ground and bends where that saves building.
/// An older line: H/V signals, blocks of 2 km in life and distant signals of their own 1 km
/// before each main signal, as measured.
const LOCAL: Class = Class { radius: RADIUS, grade: GRADE, window: WINDOW, structure_cost: 4.0, water_cost: 2.0, barriers: false, system: System::Hv, block: 512.0, braking: 256.0 };
/// The high-speed line between the two termini: wide curves, gentle gradients, and it would
/// rather bridge and tunnel than turn. Ks signals, each announcing the next.
const FAST: Class = Class { radius: 800.0, grade: 0.02, window: 128, structure_cost: 1.5, water_cost: 1.0, barriers: true, system: System::Ks, block: 256.0, braking: 256.0 };
/// How far from a station a high-speed line is walled against its noise.
const EARSHOT: f64 = 700.0;
/// How far one line keeps from another, in lattice cells.
const CLEAR: i32 = 2;

/// Where a line ends: the middle between its tracks, the way out of the station, its height.
type End = (V2, V2, i32);

/// A line's course and heights from one end to the other, keeping out of `blocked`.
fn course(s: &Survey, from: End, to: End, class: &Class, blocked: &dyn Fn(f64, f64) -> bool) -> Result<(Vec<V2>, Profile), String> {
    // Straights between two bends long enough for both to take the full radius.
    let min_run = (0.4 * class.radius / CELL as f64).ceil() as u32;
    let cfg = route::Cfg {
        cell: CELL,
        min_run,
        grade: class.grade,
        structure_cost: class.structure_cost,
        water_cost: class.water_cost,
    };
    let lattice = |p: V2| (p.x as i32, p.z as i32);
    let (h0, h1) = (route::heading(from.1), route::heading(to.1.scale(-1.0)));
    let path = route::route(s, lattice(from.0), h0, lattice(to.0), h1, &cfg, blocked)
        .ok_or_else(|| "no way through the terrain".to_string())?;
    let pts = line::centreline(&path, class.radius);
    let prof = line::profile(s, &pts, from.2 as f64, to.2 as f64, class.grade, class.window)?;
    Ok((pts, prof))
}

/// Where an overtaking station stands: its middle, the way the line runs, its height, and how far
/// its ports lie from the middle.
struct Overtaking {
    at: V2,
    dir: V2,
    h: i32,
    port: f64,
}

const OVERTAKING_NAME: &str = "Überholbahnhof";

/// The high-speed line from `from` to `to`, kept out of `boxes`: on a long line in two legs through
/// an overtaking station halfway, which needs a straight a line routed in one piece rarely has;
/// in one leg where no place for it is found.
fn fast_line(s: &Survey, from: End, to: End, boxes: &[[f64; 4]], notes: &mut Vec<String>) -> Result<(Vec<(Vec<V2>, Profile)>, Option<Overtaking>), String> {
    let outside = |boxes: &[[f64; 4]], x: f64, z: f64| !s.contains(x, z, 64.0) || boxes.iter().any(|b| x > b[0] && z > b[1] && x < b[2] && z < b[3]);
    let blocked = |x: f64, z: f64| outside(boxes, x, z);
    let whole = course(s, from, to, &FAST, &blocked)?;
    let pts = &whole.0;
    if pts.len() as f64 >= OVERTAKING_LINE {
        // Along the line routed in one piece, from its middle outwards, on dry level ground: its
        // heading the lattice heading nearest the line's there, its ports a whole number of lattice
        // steps from its middle.
        let tan = tangents(pts);
        let n = pts.len();
        let mut tried = 0;
        for i in (0..n / 4).step_by(64).flat_map(|k| [n / 2 + k, n / 2 - k]) {
            let heading = route::heading(tan[i]);
            let step = V2::new(route::DIRS[heading].0 as f64, route::DIRS[heading].1 as f64).scale(CELL as f64);
            let dir = step.norm();
            let port = ((station::OVERTAKING_HALF + 32.0) / step.len()).ceil() * step.len();
            let at = snap(pts[i]);
            let Some(h) = overtaking_ground(s, at, dir, port) else { continue };
            // Each try routes the line twice.
            tried += 1;
            if tried > 8 {
                break;
            }
            let mut more = boxes.to_vec();
            more.push(station::footprint_of(at, dir, port));
            let blocked = |x: f64, z: f64| outside(&more, x, z);
            let back = (at.sub(dir.scale(port)), dir.scale(-1.0), h);
            let front = (at.add(dir.scale(port)), dir, h);
            let (Ok(first), Ok(second)) = (course(s, from, back, &FAST, &blocked), course(s, front, to, &FAST, &blocked)) else {
                continue;
            };
            notes.push(format!("{OVERTAKING_NAME} at {:.0} {h} {:.0}", at.x, at.z));
            return Ok((vec![first, second], Some(Overtaking { at, dir, h, port })));
        }
        notes.push(format!("no {OVERTAKING_NAME}: no place for it with a way to both ends"));
    }
    Ok((vec![whole], None))
}

/// The height of an overtaking station at `at` along `dir`, if the ground there is dry and level
/// enough out to `port` either way.
fn overtaking_ground(s: &Survey, at: V2, dir: V2, port: f64) -> Option<i32> {
    let (mut lo, mut hi, mut sum, mut n) = (f64::MAX, f64::MIN, 0.0, 0);
    let mut u = -port;
    while u <= port {
        for v in [-16.0, 0.0, 16.0] {
            let p = at.add(dir.scale(u)).add(dir.right().scale(v));
            if !s.contains(p.x, p.z, 64.0) || s.water(p.x, p.z) {
                return None;
            }
            let g = s.ground(p.x, p.z);
            (lo, hi, sum, n) = (lo.min(g), hi.max(g), sum + g, n + 1);
        }
        u += 16.0;
    }
    (hi - lo <= SITE_RELIEF as f64).then(|| (sum / n as f64).round() as i32)
}

fn cell(v: f64) -> i32 {
    (v / CELL as f64).round() as i32
}

/// Marks the lattice cells along `pts` as taken, the ends left free: there the line meets its
/// station, and the next line leaves it.
fn occupy(taken: &mut std::collections::HashSet<(i32, i32)>, pts: &[V2]) {
    let ends = 4 * CELL as usize;
    for p in pts[ends..pts.len() - ends].iter().step_by(8) {
        for dx in -CLEAR..=CLEAR {
            for dz in -CLEAR..=CLEAR {
                taken.insert((cell(p.x) + dx, cell(p.z) + dz));
            }
        }
    }
}

/// Shortest high-speed line, in blocks, that gets an overtaking station halfway: in life they lie 15 to 19 km
/// apart.
const OVERTAKING_LINE: f64 = 3000.0;

/// Builds a line along `pts` between two ports and notes it in the summary.
#[allow(clippy::too_many_arguments)]
fn lay(net: &mut Net, w: &mut Works, summary: &mut Summary, name: String, pts: &[V2], prof: &Profile, from: &Port, to: &Port, line_ref: &str, class: &Class, towns: &[V2]) {
    // Fast trains are loud: barriers wherever the line passes within earshot of a station.
    // On the line measured, half of all barriers stand on its viaducts.
    let barrier: Vec<bool> = (0..pts.len())
        .map(|i| class.barriers && (prof.kind[i] == Kind::Bridge || towns.iter().any(|t| t.sub(pts[i]).len() < EARSHOT)))
        .collect();
    works::line(w, pts, prof, &barrier);
    tracks(net, pts, prof, from, to, line_ref, class);
    let count = |kind: Kind| {
        let runs: Vec<_> = prof.runs().into_iter().filter(|r| r.2 == kind).collect();
        (runs.iter().map(|r| r.1 - r.0 + 1).sum::<usize>(), runs.len())
    };
    summary.lines.push((name, pts.len(), count(Kind::Bridge), count(Kind::Tunnel)));
    for (a, b, kind) in prof.runs() {
        if kind != Kind::Open {
            let mid = (a + b) / 2;
            let at = (pts[mid].x as i32, prof.y[mid] as i32, pts[mid].z as i32);
            let ends = [a, b].map(|i| (pts[i].x as i32, pts[i].z as i32));
            summary.structures.push((kind == Kind::Bridge, b - a + 1, at, ends));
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
    let mut found = chain(found);
    for (i, site) in found.iter_mut().enumerate() {
        site.name = NAMES[i % NAMES.len()];
    }
    // A station the high-speed line cuts off from the local one is left out, and the rest is
    // planned again: the termini then face the lines that are left.
    let mut notes = Vec::new();
    loop {
        match attempt(s, chain(found), notes)? {
            Ok(done) => return Ok(done),
            Err((kept, said)) => (found, notes) = (kept, said),
        }
    }
}

/// What is left to plan again: the stations kept, and what was said about the others.
type Again = (Vec<Site>, Vec<String>);

fn attempt(s: &Survey, found: Vec<Site>, notes: Vec<String>) -> Result<Result<(Net, Works, Summary), Again>, String> {
    let last = found.len() - 1;
    // The way out of each station: for a terminus toward its neighbour and the other terminus,
    // for the others along the line.
    let toward = |i: usize, j: usize| found[j].at.sub(found[i].at).norm();
    let way: Vec<V2> = (0..=last)
        .map(|i| match i {
            0 => toward(0, 1).add(toward(0, last)),
            i if i == last => toward(last, last - 1).add(toward(last, 0)),
            i => found[i + 1].at.sub(found[i - 1].at),
        })
        .collect();
    let found: Vec<Site> = found.into_iter().zip(&way).map(|(site, dir)| turned(s, site, *dir)).collect();
    let mut net = Net::default();
    let mut w = Works::default();
    let mut summary = Summary { stations: Vec::new(), lines: Vec::new(), structures: Vec::new(), notes };
    let name = |i: usize| {
        if i == 0 || i == last { format!("{} Hbf", found[i].name) } else { found[i].name.to_string() }
    };

    // The termini: the buffers behind the site's middle, the platforms on it.
    let ends = [0, last].map(|i| {
        let out = facing(found[i].along, way[i]);
        (snap(found[i].at.sub(out.scale(station::TERMINUS_PORT / 2.0))), out, found[i].h)
    });
    // The high-speed line runs from terminus to terminus beside the local one, on the side with
    // fewer stations: the two never cross, so a station beyond it is left out. +1 is on the
    // right going from the first terminus to the last.
    let chord = ends[1].0.sub(ends[0].0);
    let on_right = found[1..last].iter().filter(|p| p.at.sub(ends[0].0).dot(chord.right()) > 0.0).count();
    let side = if 2 * on_right > last - 1 { -1.0 } else { 1.0 };
    // Looking out of the last terminus, the right of that journey is on the left.
    let beside = [side * station::TERMINUS_WIDTH, -side * station::TERMINUS_WIDTH];
    let fast_at = [0, 1].map(|k| ends[k].0.add(ends[k].1.right().scale(beside[k])));
    let mut boxes: Vec<[f64; 4]> = (0..2)
        .flat_map(|k| [station::footprint(ends[k].0, ends[k].1, true), station::footprint(fast_at[k], ends[k].1, true)])
        .collect();
    let through_box = |site: &Site| station::footprint(site.at, site.along, false);
    let fast = {
        let boxes: Vec<[f64; 4]> = boxes.iter().copied().chain(found[1..last].iter().map(through_box)).collect();
        let end = |k: usize| (fast_at[k].add(ends[k].1.scale(station::TERMINUS_PORT)), ends[k].1, ends[k].2);
        fast_line(s, end(0), end(1), &boxes, &mut summary.notes)
    };
    if let Err(e) = &fast {
        summary.notes.push(format!("no high-speed line: {e}"));
    }

    // The stations between, in the order of the line: those on the local line's side.
    let mut order = vec![0];
    for i in 1..last {
        let served = fast.as_ref().map_or(true, |(legs, _)| {
            let pts: Vec<V2> = legs.iter().flat_map(|(pts, _)| pts.iter().copied()).collect();
            let near = |k: &usize| pts[*k].sub(found[i].at).len();
            let k = (1..pts.len() - 1).min_by(|a, b| near(a).total_cmp(&near(b))).unwrap();
            let across = found[i].at.sub(pts[k]).dot(pts[k + 1].sub(pts[k - 1]).norm().right());
            across * side < -200.0
        });
        if served {
            order.push(i);
        } else {
            summary.notes.push(format!("{} is left out: it lies beyond the high-speed line", name(i)));
        }
    }
    order.push(last);
    if order.len() <= last {
        return Ok(Err((order.iter().map(|&i| found[i].clone()).collect(), summary.notes)));
    }

    let mut ports: Vec<(Option<Port>, Option<Port>)> = Vec::new();
    let mut fast_ports = Vec::new();
    for (n, &i) in order.iter().enumerate() {
        let site = &found[i];
        if i == 0 || i == last {
            let k = usize::from(i == last);
            let (at, out, h) = ends[k];
            let other = if fast.is_ok() { beside[k] } else { 0.0 };
            let port = station::terminus(&mut net, &mut w, at, out, h, &name(i), 1, other);
            ports.push(if i == 0 { (None, Some(port)) } else { (Some(port), None) });
            if fast.is_ok() {
                fast_ports.push(station::terminus(&mut net, &mut w, fast_at[k], out, h, &name(i), 5, -other));
            }
        } else {
            let along = facing(site.along, found[order[n + 1]].at.sub(found[order[n - 1]].at));
            boxes.push(station::footprint(site.at, along, false));
            let (back, front) = station::through(&mut net, &mut w, site.at, along, site.h, &name(i), LOCAL.system);
            ports.push((Some(back), Some(front)));
        }
        summary.stations.push((name(i), site.at.x as i32, site.h, site.at.z as i32));
    }

    // The overtaking station of the high-speed line.
    let overtaking = match &fast {
        Ok((_, Some(o))) => Some(station::overtaking(&mut net, &mut w, o.at, o.dir, o.h, o.port)),
        _ => None,
    };
    // So far every track is a station's: they lie on levelled ground and get their ballast here.
    for track in &net.tracks {
        works::ballast(&mut w, &track.pts);
    }
    let towns: Vec<V2> = found.iter().map(|site| site.at).collect();
    // Where the local line may not go: along the high-speed line.
    let mut taken = std::collections::HashSet::new();
    if let Ok((legs, _)) = &fast {
        // Port by port: the first terminus, the overtaking station's two if there is one, the last.
        let mut stops = vec![(None, Some(&fast_ports[0]))];
        if let Some((back, front)) = &overtaking {
            stops.push((Some(back), Some(front)));
        }
        stops.push((Some(&fast_ports[1]), None));
        let names = if overtaking.is_some() { vec![name(0), OVERTAKING_NAME.to_string(), name(last)] } else { vec![name(0), name(last)] };
        for (k, (pts, prof)) in legs.iter().enumerate() {
            let (from, to) = (stops[k].1.unwrap(), stops[k + 1].0.unwrap());
            let label = format!("high-speed line {} to {}", names[k], names[k + 1]);
            lay(&mut net, &mut w, &mut summary, label, pts, prof, from, to, &format!("{}", 5000 + k), &FAST, &towns);
            occupy(&mut taken, pts);
        }
    }
    for n in 0..order.len() - 1 {
        let from = ports[n].1.as_ref().unwrap();
        let to = ports[n + 1].0.as_ref().unwrap();
        let blocked = |x: f64, z: f64| {
            !s.contains(x, z, 64.0)
                || taken.contains(&(cell(x), cell(z)))
                || boxes.iter().any(|b| x > b[0] && z > b[1] && x < b[2] && z < b[3])
        };
        let label = format!("line {} to {}", name(order[n]), name(order[n + 1]));
        let (pts, prof) = course(s, (from.pos, from.dir, from.h), (to.pos, to.dir, to.h), &LOCAL, &blocked)
            .map_err(|e| format!("{label}: {e}"))?;
        lay(&mut net, &mut w, &mut summary, label, &pts, &prof, from, to, &format!("{}", 1000 + n), &LOCAL, &towns);
        // The next stretch keeps clear of this one, so the line never crosses itself.
        occupy(&mut taken, &pts);
    }
    Ok(Ok((net, w, summary)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn demo() -> (Net, Works, Summary) {
        plan(&Survey::synthetic(4096, 8), &Options { stations: 3, spacing: 900.0 }).expect("a network")
    }

    #[test]
    fn three_stations_are_joined_by_two_lines_and_a_high_speed_line() {
        let (net, works, summary) = demo();
        assert_eq!(summary.stations.len(), 3);
        assert_eq!(summary.lines.len(), 3);
        assert!(summary.lines[0].0.starts_with("high-speed"), "{:?}", summary.notes);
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
        // Four buffers and two stabling tracks at each terminus, for each of its two lines.
        assert_eq!(dead_ends, 24);
    }

    fn has(tags: &crate::net::Tags, key: &str) -> bool {
        tags.iter().any(|(k, _)| *k == key)
    }

    #[test]
    fn the_two_lines_never_cross() {
        let (net, _, summary) = demo();
        let line = |fast: bool| -> Vec<V2> {
            net.tracks
                .iter()
                .filter(|t| t.tags.iter().any(|(k, v)| *k == "ref" && (v == "5000") == fast))
                .flat_map(|t| t.pts.iter().map(|p| V2::new(p[0], p[2])))
                .collect()
        };
        let termini: Vec<V2> =
            [0, summary.stations.len() - 1].iter().map(|&i| V2::new(summary.stations[i].1 as f64, summary.stations[i].3 as f64)).collect();
        let local = line(false);
        // Away from the termini, where they run side by side into the station.
        for p in line(true).iter().filter(|p| termini.iter().all(|t| t.sub(**p).len() > 400.0)) {
            let nearest = local.iter().map(|q| q.sub(*p).len()).fold(f64::MAX, f64::min);
            assert!(nearest > 16.0, "the lines meet at {} {}", p.x, p.z);
        }
    }

    #[test]
    fn each_line_is_signalled_in_its_system() {
        let (net, _, _) = demo();
        let count = |key: &str, value: &str| net.features.iter().filter(|f| f.tags.iter().any(|(k, v)| *k == key && v == value)).count();
        // The high-speed line and the termini in Ks, each signal announcing the next.
        assert!(count("railway:signal:combined", "DE-ESO:ks") > 0);
        // The local line in H/V, with distant signals of their own.
        assert!(count("railway:signal:main", "DE-ESO:hp") > 0);
        let alone = net.features.iter().filter(|f| has(&f.tags, "railway:signal:distant") && !has(&f.tags, "railway:signal:main")).count();
        assert!(alone > 0);
        // Two stabling tracks with a shunting signal each, at both halves of both termini.
        assert_eq!(count("railway:signal:minor", "DE-ESO:sh"), 8);
        // The four exit signals of each half hang from a signal bridge.
        assert_eq!(count("railway:signal:position", "bridge"), 16);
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

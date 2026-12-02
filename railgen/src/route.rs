//! Finds the course of a line between two stations: the cheapest way over the terrain that a
//! train can take, leaving and arriving along the stations' tracks and never turning tighter
//! than its curve radius allows.

use crate::geom::V2;
use crate::survey::Survey;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};

/// The sixteen headings a line may take between lattice points, clockwise from east.
pub const DIRS: [(i32, i32); 16] = [
    (1, 0),
    (2, 1),
    (1, 1),
    (1, 2),
    (0, 1),
    (-1, 2),
    (-1, 1),
    (-2, 1),
    (-1, 0),
    (-2, -1),
    (-1, -1),
    (-1, -2),
    (0, -1),
    (1, -2),
    (1, -1),
    (2, -1),
];

/// The heading index of an axis direction.
pub fn heading(dir: V2) -> usize {
    (0..16)
        .max_by(|&a, &b| {
            let d = |h: usize| V2::new(DIRS[h].0 as f64, DIRS[h].1 as f64).norm().dot(dir);
            d(a).total_cmp(&d(b))
        })
        .unwrap()
}

pub struct Cfg {
    /// Blocks between lattice points; stations stand on the lattice.
    pub cell: i32,
    /// Lattice steps a line runs straight before it may turn again: sets the curve radius.
    pub min_run: u32,
    /// The gradient the line is built for.
    pub grade: f64,
    /// How much dearer than level ground the steepest ground is: there the line tunnels or
    /// bridges, and a low cap lets it do so rather than go around.
    pub structure_cost: f64,
    /// How much dearer a block over water is.
    pub water_cost: f64,
    /// What a change of heading costs, in lattice cells of open line.
    pub turn_cost: f64,
}

/// Lattice points from `from` to `to`, leaving along heading `h0` and arriving along `h1`.
/// `blocked` keeps the line out of places, other stations above all.
/// The least margin the search keeps around the two ends, in blocks.
const REACH: f64 = 1500.0;
/// Most states the search takes from its queue before it gives up.
const MAX_STEPS: usize = 12_000_000;

/// A quick hash for the search's state numbers, which are spread well enough already.
#[derive(Default)]
struct Mix(u64);

impl Hasher for Mix {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ b as u64).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
        }
    }

    fn write_u64(&mut self, v: u64) {
        self.0 = (v ^ (v >> 29)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

pub fn route(
    s: &Survey,
    from: (i32, i32),
    h0: usize,
    to: (i32, i32),
    h1: usize,
    c: &Cfg,
    blocked: &dyn Fn(f64, f64) -> bool,
) -> Option<Vec<V2>> {
    let cell = c.cell;
    // Only around the two ends, as far again as they lie apart and at least `REACH`: a line goes
    // no further out of its way, and the search keeps to a size that fits a large survey.
    let apart = (((to.0 - from.0) as f64).powi(2) + ((to.1 - from.1) as f64).powi(2)).sqrt();
    let margin = (apart * 0.6).max(REACH) as i32;
    let snap = |v: i32| v.div_euclid(cell) * cell;
    let ox = snap(from.0.min(to.0) - margin).max(s.min_x.div_euclid(cell) * cell + cell);
    let oz = snap(from.1.min(to.1) - margin).max(s.min_z.div_euclid(cell) * cell + cell);
    let nx = ((s.max_x().min(from.0.max(to.0) + margin) - ox) / cell) as i64;
    let nz = ((s.max_z().min(from.1.max(to.1) + margin) - oz) / cell) as i64;
    if nx < 2 || nz < 2 {
        return None;
    }
    let runs = c.min_run as i64 + 1;
    let lattice = |x: i32, z: i32| -> Option<(i64, i64)> {
        let (ix, iz) = (((x - ox) / cell) as i64, ((z - oz) / cell) as i64);
        ((x - ox) % cell == 0 && (z - oz) % cell == 0 && ix >= 0 && iz >= 0 && ix < nx && iz < nz)
            .then_some((ix, iz))
    };
    let (sx, sz) = lattice(from.0, from.1)?;
    let (gx, gz) = lattice(to.0, to.1)?;
    let world = |ix: i64, iz: i64| V2::new((ox as i64 + ix * cell as i64) as f64, (oz as i64 + iz * cell as i64) as f64);

    // The ground as a line sees it: evened over its own width of cut and fill.
    let mut smooth = vec![0f32; (nx * nz) as usize];
    for iz in 0..nz {
        for ix in 0..nx {
            let p = world(ix, iz);
            let mut sum = 0.0;
            for dz in [-1.0, 0.0, 1.0] {
                for dx in [-1.0, 0.0, 1.0] {
                    sum += s.ground(p.x + dx * cell as f64, p.z + dz * cell as f64);
                }
            }
            smooth[(iz * nx + ix) as usize] = (sum / 9.0) as f32;
        }
    }

    let index = |ix: i64, iz: i64, h: usize, run: i64| (((iz * nx + ix) * 16 + h as i64) * runs + run) as u64;
    // Only the states the search reaches, each with its cost and the state it came from: a long
    // line's whole lattice of states would not fit in memory.
    let mut best: HashMap<u64, (f32, u64), BuildHasherDefault<Mix>> = HashMap::default();
    let mut heap = BinaryHeap::new();
    // Leaning toward the goal the longer the way: a little less than the cheapest way, found
    // with far fewer steps.
    let lean = (1.0 + apart / 4000.0).min(3.0) as f32;
    let estimate = |ix: i64, iz: i64| (((ix - gx).pow(2) + (iz - gz).pow(2)) as f32).sqrt() * cell as f32 * lean;
    let start = index(sx, sz, h0, 0);
    best.insert(start, (0.0, u64::MAX));
    heap.push((Reverse((estimate(sx, sz) * 8.0) as u64), start));
    let mut goal = None;

    let mut popped = 0usize;
    // More for a longer way.
    let max_steps = (MAX_STEPS as f64 * (apart / 3000.0).max(1.0)) as usize;
    while let Some((Reverse(key), state)) = heap.pop() {
        // A search that has gone this far finds no way worth building: give up.
        popped += 1;
        if popped > max_steps {
            if std::env::var("RAILGEN_DEBUG").is_ok() {
                eprintln!("route {from:?} to {to:?}: gave up after {popped} steps, {} states", best.len());
            }
            return None;
        }
        let run = state as i64 % runs;
        let h = (state as i64 / runs % 16) as usize;
        let at = state as i64 / runs / 16;
        let (ix, iz) = (at % nx, at / nx);
        if ix == gx && iz == gz && h == h1 && run == runs - 1 {
            goal = Some(state);
            break;
        }
        let here = best[&state].0;
        // Popped again after a cheaper way was found: that one was handled already.
        if key > ((here + estimate(ix, iz)) * 8.0) as u64 + 1 {
            continue;
        }
        for turn in [-1i64, 0, 1] {
            if turn != 0 && run < runs - 1 {
                continue;
            }
            let nh = ((h as i64 + turn).rem_euclid(16)) as usize;
            let (dx, dz) = (DIRS[nh].0 as i64, DIRS[nh].1 as i64);
            let (jx, jz) = (ix + dx, iz + dz);
            if jx < 0 || jz < 0 || jx >= nx || jz >= nz {
                continue;
            }
            let (a, b) = (world(ix, iz), world(jx, jz));
            let mid = a.add(b).scale(0.5);
            if blocked(b.x, b.z) || blocked(mid.x, mid.z) {
                continue;
            }
            let steps = if dx.abs() + dz.abs() == 3 { 2 } else { 1 };
            let len = b.sub(a).len();
            let rise = (smooth[(jz * nx + jx) as usize] - smooth[(iz * nx + ix) as usize]).abs() as f64;
            let over = ((rise / len - c.grade) / c.grade).max(0.0);
            // Water costs by its depth: a line crosses a river, and goes around a sea.
            let depth = [b, mid].iter().map(|p| s.surface(p.x, p.z) - s.ground(p.x, p.z)).fold(0.0, f64::max);
            let wet = s.water(b.x, b.z) || s.water(mid.x, mid.z);
            let water = if wet { c.water_cost * (1.0 + (depth / 6.0).min(6.0)) } else { 0.0 };
            let mut cost = len * (1.0 + (1.5 * over).min(c.structure_cost) + water);
            if turn != 0 {
                cost += c.turn_cost * cell as f64;
            }
            let nrun = if turn != 0 { steps.min(runs - 1) } else { (run + steps).min(runs - 1) };
            let next = index(jx, jz, nh, nrun);
            let total = here + cost as f32;
            if best.get(&next).is_none_or(|&(known, _)| total < known) {
                best.insert(next, (total, state));
                heap.push((Reverse(((total + estimate(jx, jz)) * 8.0) as u64), next));
            }
        }
    }

    if goal.is_none() && std::env::var("RAILGEN_DEBUG").is_ok() {
        eprintln!("route {from:?} to {to:?}: no way after {popped} steps, grid {nx} x {nz}");
    }
    let mut state = goal?;
    let mut out = Vec::new();
    loop {
        let at = state as i64 / runs / 16;
        out.push(world(at % nx, at / nx));
        match best[&state].1 {
            u64::MAX => break,
            before => state = before,
        }
    }
    out.reverse();
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_route_leaves_and_arrives_along_the_station_tracks() {
        let s = Survey::synthetic(4096, 8);
        let cfg = Cfg { cell: 16, min_run: 3, grade: 0.03, structure_cost: 4.0, water_cost: 3.0, turn_cost: 0.3 };
        let path = route(&s, (-800, -640), 0, (800, 320), 0, &cfg, &|_, _| false).expect("a way");
        assert_eq!(path[0], V2::new(-800.0, -640.0));
        assert_eq!(*path.last().unwrap(), V2::new(800.0, 320.0));
        // Straight east out of the first station and into the second.
        assert_eq!(path[1].z, path[0].z);
        assert_eq!(path[path.len() - 2].z, path[path.len() - 1].z);
    }
}

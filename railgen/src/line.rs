//! A line's course as straights and arcs, and its heights: a profile that keeps to the line's
//! gradient and follows the ground where it can, with bridges and tunnels where it cannot.

use crate::geom::{resample, V2};
use crate::survey::Survey;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Open,
    Bridge,
    Tunnel,
}

/// Blocks at each end of a line kept level with its station.
pub const LEAD: usize = 32;
/// Height above the ground from which a line is carried on a bridge instead of an embankment.
const BRIDGE_HEIGHT: f64 = 10.0;
/// Depth below the ground from which a line runs in a tunnel instead of a cutting.
const TUNNEL_DEPTH: f64 = 13.0;
/// Clear height a bridge keeps over water.
const WATER_CLEARANCE: f64 = 7.0;
/// Clear height over water at least this wide, in blocks along the line: a sea or a broad river,
/// with boats on it.
const SHIP_CLEARANCE: f64 = 14.0;
const SHIP_WATER: usize = 100;
/// Shortest bridge over dry ground; a shorter dip is filled.
const MIN_BRIDGE: usize = 16;
/// Shortest tunnel; a shorter ridge is cut through.
const MIN_TUNNEL: usize = 40;
/// Longest stretch of open line between two bridges that is bridged with them.
const BRIDGE_GAP: usize = 24;

/// The course through lattice points `poly` as straights joined by arcs of `radius` (less where
/// two bends lie close), one point a block.
pub fn centreline(poly: &[V2], radius: f64) -> Vec<V2> {
    // Corners only: points on a straight carry nothing.
    let mut corners = vec![poly[0]];
    for i in 1..poly.len() - 1 {
        let a = poly[i].sub(*corners.last().unwrap()).norm();
        let b = poly[i + 1].sub(poly[i]).norm();
        if a.cross(b).abs() > 1e-9 {
            corners.push(poly[i]);
        }
    }
    corners.push(*poly.last().unwrap());

    let mut dense = vec![corners[0]];
    for i in 1..corners.len() - 1 {
        let (p, v, n) = (corners[i - 1], corners[i], corners[i + 1]);
        let (d1, d2) = (v.sub(p).norm(), n.sub(v).norm());
        let angle = d1.cross(d2).atan2(d1.dot(d2));
        let half = (angle.abs() / 2.0).tan();
        // Each bend may take half of the straights either side of it.
        let room = 0.5 * v.sub(p).len().min(n.sub(v).len());
        let tangent = (radius * half).min(room);
        let r = tangent / half;
        let start = v.sub(d1.scale(tangent));
        let side = if angle > 0.0 { d1.right() } else { d1.right().scale(-1.0) };
        let centre = start.add(side.scale(r));
        dense.push(start);
        let steps = ((r * angle.abs()) / 0.25).ceil().max(1.0) as usize;
        let from = start.sub(centre);
        for k in 1..=steps {
            let t = angle * k as f64 / steps as f64;
            let (sin, cos) = t.sin_cos();
            dense.push(centre.add(V2::new(from.x * cos - from.z * sin, from.x * sin + from.z * cos)));
        }
    }
    dense.push(*corners.last().unwrap());
    resample(&dense, 1.0)
}

pub struct Profile {
    /// Rail height at each point of the course.
    pub y: Vec<f64>,
    pub kind: Vec<Kind>,
    /// The ground there, or the water's surface.
    pub ground: Vec<f64>,
    /// Whether there is water there.
    pub wet: Vec<bool>,
}

impl Profile {
    /// Runs of one kind as (first, last, kind), in order.
    pub fn runs(&self) -> Vec<(usize, usize, Kind)> {
        let mut out: Vec<(usize, usize, Kind)> = Vec::new();
        for (i, &k) in self.kind.iter().enumerate() {
            match out.last_mut() {
                Some(run) if run.2 == k => run.1 = i,
                _ => out.push((i, i, k)),
            }
        }
        out
    }

    #[cfg(test)]
    pub fn steepest(&self) -> f64 {
        self.y.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max)
    }
}

fn box_smooth(v: &[f64], half: usize, passes: usize) -> Vec<f64> {
    let n = v.len();
    let mut cur = v.to_vec();
    for _ in 0..passes {
        let mut prefix = vec![0.0; n + 1];
        for i in 0..n {
            prefix[i + 1] = prefix[i] + cur[i];
        }
        cur = (0..n)
            .map(|i| {
                // Past the ends the end value goes on, so the ends keep their height.
                let (lo, hi) = (i as i64 - half as i64, i + half);
                let mut sum = prefix[hi.min(n - 1) + 1] - prefix[lo.max(0) as usize];
                sum += (-lo).max(0) as f64 * cur[0] + hi.saturating_sub(n - 1) as f64 * cur[n - 1];
                sum / (2 * half + 1) as f64
            })
            .collect();
    }
    cur
}

/// The heights of a line along `pts` (a block apart) from a station at `h0` to one at `h1`,
/// never steeper than `grade`; `window` is how far the line looks to even out the ground, the
/// longer the more it bridges and tunnels.
pub fn profile(s: &Survey, pts: &[V2], h0: f64, h1: f64, grade: f64, window: usize) -> Result<Profile, String> {
    let n = pts.len();
    if n < 4 * LEAD {
        return Err(format!("line of {n} blocks is too short between its stations"));
    }
    let wet: Vec<bool> = pts.iter().map(|p| s.water(p.x, p.z)).collect();
    let ground: Vec<f64> = pts
        .iter()
        .zip(&wet)
        .map(|(p, &w)| if w { s.surface(p.x, p.z) } else { s.ground(p.x, p.z) })
        .collect();
    let wanted: Vec<f64> = ground
        .iter()
        .zip(&wet)
        .map(|(&g, &w)| if w { g + WATER_CLEARANCE } else { g })
        .collect();
    let mut y = box_smooth(&wanted, window, 3);
    let pin = |y: &mut [f64]| {
        y[..LEAD].fill(h0);
        y[n - LEAD..].fill(h1);
    };
    let step = pts[1].sub(pts[0]).len() * grade;
    // Over a sea or a broad river the bridge keeps room for ships under it however the average
    // runs: the line climbs to it as steeply as it may.
    let mut a = 0;
    while a < n {
        let b = (a..n).find(|&i| !wet[i]).unwrap_or(n);
        if b - a >= SHIP_WATER {
            for i in a..b {
                y[i] = y[i].max(ground[i] + SHIP_CLEARANCE);
            }
        }
        a = b + 1;
    }
    for i in 1..n {
        y[i] = y[i].max(y[i - 1] - step);
    }
    for i in (0..n - 1).rev() {
        y[i] = y[i].max(y[i + 1] - step);
    }
    pin(&mut y);
    for i in 1..n - LEAD {
        y[i] = y[i].clamp(y[i - 1] - step, y[i - 1] + step);
    }
    for i in (0..n - LEAD).rev() {
        y[i] = y[i].clamp(y[i + 1] - step, y[i + 1] + step);
    }
    if (y[LEAD - 1] - h0).abs() > 1e-6 {
        return Err(format!(
            "stations {:.0} blocks apart in height are too close for a gradient of {grade}",
            (h1 - h0).abs()
        ));
    }
    // Round the kinks the limits left; a moving average never steepens a slope.
    let reach = LEAD / 3;
    let mut y = box_smooth(&y, reach, 2);
    // Out of the average's reach the ends are level; make them exactly so.
    y[..LEAD - 2 * reach].fill(h0);
    y[n - (LEAD - 2 * reach)..].fill(h1);

    let kind = classify(&y, &ground, &wet);
    Ok(Profile { y, kind, ground, wet })
}

impl Profile {
    /// Bends the line at point `at` to at least (`up`) or at most height `h` over `half` points either side, and
    /// beyond them back to its course no steeper than `step` a point: so one line passes over another with room
    /// under it. Leaves the line as it was and answers false where its ends at the stations would have to move.
    pub fn bend(&mut self, at: usize, half: usize, h: f64, up: bool, step: f64) -> bool {
        let n = self.y.len();
        let y: Vec<f64> = (0..n)
            .map(|i| {
                let off = (i.abs_diff(at).saturating_sub(half)) as f64 * step;
                if up { self.y[i].max(h - off) } else { self.y[i].min(h + off) }
            })
            .collect();
        if (0..LEAD).chain(n - LEAD..n).any(|i| (y[i] - self.y[i]).abs() > 1e-6) {
            return false;
        }
        self.y = y;
        self.kind = classify(&self.y, &self.ground, &self.wet);
        true
    }

    /// Makes points `from..=to` a bridge (over another line), within the open ends at the stations.
    pub fn bridge(&mut self, from: usize, to: usize) {
        let n = self.y.len();
        for i in from.max(LEAD)..=to.min(n - LEAD - 1) {
            self.kind[i] = Kind::Bridge;
        }
    }
}

/// What a line is at each point, by how far it lies over or under the ground: open, bridge or tunnel, with bridges
/// over short gaps joined, and bridges and tunnels too short to build left open (a brook still gets its bridge).
fn classify(y: &[f64], ground: &[f64], wet: &[bool]) -> Vec<Kind> {
    let n = y.len();
    let mut kind: Vec<Kind> = (0..n)
        .map(|i| {
            let over = y[i] - ground[i];
            if i < LEAD || i >= n - LEAD {
                Kind::Open
            } else if wet[i] || over >= BRIDGE_HEIGHT {
                Kind::Bridge
            } else if over <= -TUNNEL_DEPTH {
                Kind::Tunnel
            } else {
                Kind::Open
            }
        })
        .collect();
    let runs = |kind: &[Kind]| Profile { y: Vec::new(), kind: kind.to_vec(), ground: Vec::new(), wet: Vec::new() }.runs();
    for (a, b, k) in runs(&kind) {
        let short_gap = k == Kind::Open
            && b - a < BRIDGE_GAP
            && a >= LEAD
            && a > 0
            && kind[a - 1] == Kind::Bridge
            && kind.get(b + 1) == Some(&Kind::Bridge);
        if short_gap {
            kind[a..=b].fill(Kind::Bridge);
        }
    }
    for (a, b, k) in runs(&kind) {
        let len = b - a + 1;
        if k == Kind::Bridge && len < MIN_BRIDGE && wet[a..=b].iter().any(|&w| w) {
            // A brook still gets a bridge, one long enough to look like it.
            let more = (MIN_BRIDGE - len + 1) / 2;
            kind[a.saturating_sub(more).max(LEAD)..=(b + more).min(n - LEAD - 1)].fill(Kind::Bridge);
        } else if (k == Kind::Bridge && len < MIN_BRIDGE) || (k == Kind::Tunnel && len < MIN_TUNNEL) {
            kind[a..=b].fill(Kind::Open);
        }
    }
    kind
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_right_angle_is_rounded_to_the_radius() {
        let poly = [V2::new(0.0, 0.0), V2::new(400.0, 0.0), V2::new(400.0, 400.0)];
        let line = centreline(&poly, 120.0);
        assert_eq!(line[0], poly[0]);
        assert_eq!(*line.last().unwrap(), poly[2]);
        // The arc's middle lies on the circle about (280, 120).
        let nearest = line
            .iter()
            .map(|p| (p.sub(V2::new(280.0, 120.0)).len() - 120.0).abs())
            .fold(f64::MAX, f64::min);
        assert!(nearest < 0.01, "{nearest}");
        for w in line.windows(2) {
            let d = w[1].sub(w[0]).len();
            assert!((d - 1.0).abs() < 0.05, "{d}");
        }
    }

    #[test]
    fn a_profile_keeps_its_gradient_and_its_stations() {
        let s = Survey::synthetic(4096, 8);
        let pts: Vec<V2> = (0..1600).map(|i| V2::new(-800.0 + i as f64, -300.0 + i as f64 * 0.4)).collect();
        let p = profile(&s, &pts, 80.0, 86.0, 0.03, 48).unwrap();
        assert!(p.steepest() <= 0.03 * pts[1].sub(pts[0]).len() + 1e-9, "{}", p.steepest());
        assert_eq!(p.y[0], 80.0);
        assert_eq!(*p.y.last().unwrap(), 86.0);
        assert!(p.kind[..LEAD].iter().all(|&k| k == Kind::Open));
    }
}

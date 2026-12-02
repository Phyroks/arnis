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
/// The mast's middle from the track's middle: clear of a train three blocks wide by a block.
const MAST: f64 = 2.7;
/// The cantilever block over the rail, and the contact wire below it.
const ARM_HEIGHT: i32 = 6;
const WIRE_BELOW: f64 = 0.6;
/// Least distance of a mast from any other track's middle.
const CLEAR: f64 = 2.6;
/// Least distance of a mast from a signal's mast or a board's post: two blocks.
const SIGNAL_CLEAR: f64 = 2.0;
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
}

pub struct Catenary {
    arms: Vec<Arm>,
    spans: Vec<(usize, usize)>,
}

/// The overhead line for every track of `net`.
pub fn plan(net: &Net) -> Catenary {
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
    let free = |own: usize, p: V2| {
        let (cx, cz) = ((p.x / 8.0).floor() as i32, (p.z / 8.0).floor() as i32);
        let tracks_clear = (cx - 1..=cx + 1)
            .flat_map(|x| (cz - 1..=cz + 1).map(move |z| (x, z)))
            .filter_map(|c| near.get(&c))
            .flatten()
            .all(|(k, q)| *k == own || q.sub(p).len() >= CLEAR);
        tracks_clear && signals.iter().all(|s| s.sub(p).len() >= SIGNAL_CLEAR)
    };

    let mut arms: Vec<Arm> = Vec::new();
    let mut at: HashMap<[i32; 3], usize> = HashMap::new();
    let mut spans = Vec::new();
    for (k, pts) in lines.iter().enumerate() {
        if pts.len() < 2 {
            continue;
        }
        let mut last: Option<usize> = None;
        let mut i = 0;
        let mut count = 0u32;
        loop {
            let p = pts[i];
            let here = V2::new(p[0], p[2]);
            let ahead = V2::new(pts[(i + 1).min(pts.len() - 1)][0], pts[(i + 1).min(pts.len() - 1)][2])
                .sub(V2::new(pts[i.saturating_sub(1)][0], pts[i.saturating_sub(1)][2]))
                .norm();
            // Right of the way the track is drawn, else left; none where neither is clear.
            let placed = [1.0, -1.0].into_iter().find_map(|side| {
                let mast = here.add(ahead.right().scale(side * MAST));
                free(k, mast).then_some((side, mast))
            });
            if let Some((side, mast)) = placed {
                let toward = ahead.right().scale(-side);
                let rail = p[1].round() as i32;
                // The cantilever block is the one next to the mast's, toward the track.
                let cant = mast.add(toward);
                let pos = [block(cant.x), rail + ARM_HEIGHT, block(cant.z)];
                let index = *at.entry(pos).or_insert_with(|| {
                    // Minecraft's yaw: south 0°, west 90°, north 180°, east 270°.
                    let yaw = (-toward.x).atan2(toward.z);
                    let yaw16 = (yaw.to_degrees().rem_euclid(360.0) / 22.5).round() as u32 % 16;
                    // From the mast's middle to the wire, the mod counts half a block more.
                    let width = (mast.sub(here).len() - 0.5).clamp(1.5, 6.5);
                    arms.push(Arm { pos, yaw16, width, stagger: if count % 2 == 0 { 1 } else { 2 } });
                    arms.len() - 1
                });
                count += 1;
                if let Some(prev) = last {
                    if prev != index {
                        spans.push((prev, index));
                    }
                }
                last = Some(index);
            }
            if i == pts.len() - 1 {
                break;
            }
            i = next(pts, i);
        }
    }
    Catenary { arms, spans }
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

    pub fn write(&self, dir: &Path) -> std::io::Result<()> {
        let arms: Vec<_> = self
            .arms
            .iter()
            .map(|a| json!([a.pos[0], a.pos[1], a.pos[2], a.yaw16, (a.width * 100.0).round() / 100.0, WIRE_BELOW, a.stagger]))
            .collect();
        let spans: Vec<_> = self.spans.iter().map(|&(a, b)| json!([a, b])).collect();
        let root = json!({
            "format": "cor-rail-catenary",
            "version": 1,
            // Each arm: cantilever x, y, z; yaw in sixteenths of a turn from south; width from the
            // mast to the wire; the wire's depth below the arm; 0 middle, 1 in, 2 out.
            "arms": arms,
            "spans": spans,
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
        let c = plan(&net);
        // At most a span apart, the last mast at the track's end.
        let xs: Vec<i32> = c.arms.iter().map(|a| a.pos[0]).collect();
        assert!(xs.windows(2).all(|w| w[1] - w[0] <= SPAN as i32), "{xs:?}");
        // At x 200.5, in the block a half up as all of railgen rounds it.
        assert_eq!(*xs.last().unwrap(), 201);
        assert_eq!(c.spans.len(), c.arms.len() - 1);
        // Along +x the right is +z: the masts there, the arms pointing back to the track (north).
        assert!(c.arms.iter().all(|arm| arm.pos[2] == 2 && arm.yaw16 == 8), "{:?}", c.arms.iter().map(|a| (a.pos, a.yaw16)).collect::<Vec<_>>());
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
        let c = plan(&net);
        let quarter = std::f64::consts::FRAC_PI_2 * r;
        assert!(c.arms.len() as f64 > quarter / SPAN + 2.0, "{} masts on {quarter:.0} blocks", c.arms.len());
    }
}

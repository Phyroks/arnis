//! Flat vectors in block coordinates: x east, z south.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct V2 {
    pub x: f64,
    pub z: f64,
}

impl V2 {
    pub const fn new(x: f64, z: f64) -> Self {
        Self { x, z }
    }
    pub fn add(self, o: V2) -> V2 {
        V2::new(self.x + o.x, self.z + o.z)
    }
    pub fn sub(self, o: V2) -> V2 {
        V2::new(self.x - o.x, self.z - o.z)
    }
    pub fn scale(self, k: f64) -> V2 {
        V2::new(self.x * k, self.z * k)
    }
    pub fn len(self) -> f64 {
        self.x.hypot(self.z)
    }
    pub fn norm(self) -> V2 {
        let l = self.len();
        if l < 1e-12 {
            self
        } else {
            self.scale(1.0 / l)
        }
    }
    pub fn dot(self, o: V2) -> f64 {
        self.x * o.x + self.z * o.z
    }
    pub fn cross(self, o: V2) -> f64 {
        self.x * o.z - self.z * o.x
    }
    /// The right-hand side of someone travelling along `self`: east turns to south.
    pub fn right(self) -> V2 {
        V2::new(-self.z, self.x)
    }
}

/// The block a coordinate falls in. Halves go up, on both sides of zero, so two tracks 5 apart
/// stay 5 apart wherever they lie.
pub fn block(v: f64) -> i32 {
    (v + 0.5).floor() as i32
}

/// Points along `pts` at even spacing near `step`, both ends kept.
pub fn resample(pts: &[V2], step: f64) -> Vec<V2> {
    let mut total = 0.0;
    for w in pts.windows(2) {
        total += w[1].sub(w[0]).len();
    }
    let n = (total / step).round().max(1.0) as usize;
    let spacing = total / n as f64;
    let mut out = Vec::with_capacity(n + 1);
    out.push(pts[0]);
    let (mut seg, mut seg_start) = (0, 0.0);
    for k in 1..n {
        let target = k as f64 * spacing;
        loop {
            let l = pts[seg + 1].sub(pts[seg]).len();
            if seg_start + l >= target || seg + 2 >= pts.len() {
                let t = if l < 1e-12 { 0.0 } else { ((target - seg_start) / l).clamp(0.0, 1.0) };
                out.push(pts[seg].add(pts[seg + 1].sub(pts[seg]).scale(t)));
                break;
            }
            seg_start += l;
            seg += 1;
        }
    }
    out.push(*pts.last().unwrap());
    out
}

/// The direction of travel at each point of a polyline.
pub fn tangents(pts: &[V2]) -> Vec<V2> {
    (0..pts.len())
        .map(|i| {
            let a = pts[i.saturating_sub(1)];
            let b = pts[(i + 1).min(pts.len() - 1)];
            b.sub(a).norm()
        })
        .collect()
}

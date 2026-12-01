//! The terrain as the game's generator reports it: `/cor survey` writes the height of the ground
//! and of the surface (water included) on a grid, before any chunk exists.

use serde::{Deserialize, Serialize};
use std::path::Path;

pub const FILE_NAME: &str = "rail_survey.json";
const FORMAT: &str = "cor-rail-survey";

#[derive(Serialize, Deserialize)]
pub struct Survey {
    pub format: String,
    pub version: u32,
    /// World coordinates of the first sample.
    pub min_x: i32,
    pub min_z: i32,
    /// Blocks between samples.
    pub step: i32,
    /// Samples along x and along z.
    pub width: usize,
    pub depth: usize,
    pub sea_level: i32,
    /// The top solid block of each sample, row by row (z outer, x inner).
    pub ground: Vec<i32>,
    /// The top block with water counted; above `ground` where water stands.
    pub surface: Vec<i32>,
}

impl Survey {
    pub fn load(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let s: Survey = serde_json::from_reader(std::io::BufReader::new(file))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if s.format != FORMAT || s.version != 1 {
            return Err(format!("{}: not a {FORMAT} version 1 file", path.display()));
        }
        let n = s.width * s.depth;
        if s.step <= 0 || s.width < 2 || s.depth < 2 || s.ground.len() != n || s.surface.len() != n {
            return Err(format!("{}: grid sizes do not match", path.display()));
        }
        Ok(s)
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let file = std::io::BufWriter::new(std::fs::File::create(path)?);
        serde_json::to_writer(file, self).map_err(std::io::Error::other)
    }

    pub fn max_x(&self) -> i32 {
        self.min_x + (self.width as i32 - 1) * self.step
    }

    pub fn max_z(&self) -> i32 {
        self.min_z + (self.depth as i32 - 1) * self.step
    }

    /// Whether a point lies at least `margin` blocks inside the surveyed area.
    pub fn contains(&self, x: f64, z: f64, margin: f64) -> bool {
        x >= self.min_x as f64 + margin
            && z >= self.min_z as f64 + margin
            && x <= self.max_x() as f64 - margin
            && z <= self.max_z() as f64 - margin
    }

    fn cell(&self, x: f64, z: f64) -> (usize, usize, f64, f64) {
        let fx = ((x - self.min_x as f64) / self.step as f64).clamp(0.0, self.width as f64 - 1.0);
        let fz = ((z - self.min_z as f64) / self.step as f64).clamp(0.0, self.depth as f64 - 1.0);
        let ix = (fx.floor() as usize).min(self.width - 2);
        let iz = (fz.floor() as usize).min(self.depth - 2);
        (ix, iz, fx - ix as f64, fz - iz as f64)
    }

    /// Ground height between the samples.
    pub fn ground(&self, x: f64, z: f64) -> f64 {
        let (ix, iz, tx, tz) = self.cell(x, z);
        let g = |i: usize, j: usize| self.ground[j * self.width + i] as f64;
        let a = g(ix, iz) * (1.0 - tx) + g(ix + 1, iz) * tx;
        let b = g(ix, iz + 1) * (1.0 - tx) + g(ix + 1, iz + 1) * tx;
        a * (1.0 - tz) + b * tz
    }

    fn nearest(&self, x: f64, z: f64) -> usize {
        let (ix, iz, tx, tz) = self.cell(x, z);
        (iz + (tz >= 0.5) as usize) * self.width + ix + (tx >= 0.5) as usize
    }

    /// Whether water stands at the nearest sample.
    pub fn water(&self, x: f64, z: f64) -> bool {
        let i = self.nearest(x, z);
        self.surface[i] > self.ground[i]
    }

    /// The water's surface at the nearest sample, or the ground where it is dry.
    pub fn surface(&self, x: f64, z: f64) -> f64 {
        self.surface[self.nearest(x, z)] as f64
    }

    /// Rolling hills with a river through them, for trying the planner without a game.
    pub fn synthetic(size: i32, step: i32) -> Self {
        let n = (size / step) as usize + 1;
        let sea = 63;
        let mut ground = Vec::with_capacity(n * n);
        let mut surface = Vec::with_capacity(n * n);
        for j in 0..n {
            for i in 0..n {
                let x = (i as i32 * step - size / 2) as f64;
                let z = (j as i32 * step - size / 2) as f64;
                let hills = 26.0 * (x / 310.0 + 1.3 * (z / 470.0).sin()).sin() * (z / 260.0).cos()
                    + 9.0 * (x / 90.0 + z / 130.0).sin();
                let river = z - 180.0 * (x / 420.0).sin();
                let valley = 34.0 * (-(river / 70.0).powi(2)).exp();
                let g = (82.0 + hills - valley).round() as i32;
                ground.push(g);
                surface.push(g.max(sea));
            }
        }
        Survey {
            format: FORMAT.into(),
            version: 1,
            min_x: -size / 2,
            min_z: -size / 2,
            step,
            width: n,
            depth: n,
            sea_level: sea,
            ground,
            surface,
        }
    }
}

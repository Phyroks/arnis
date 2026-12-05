//! A small picture of the plan for an app to draw before anything is built: the terrain coarsely, the stations, the
//! tracks by kind and the bridges and tunnels, in `rail_preview.json` beside the plan.

use crate::net::Net;
use crate::plan::Summary;
use crate::survey::Survey;
use serde_json::json;
use std::path::Path;

pub const FILE_NAME: &str = "rail_preview.json";
/// Samples of terrain along the longer side at most.
const TERRAIN_SIDE: usize = 256;
/// Least distance between two points kept of a track.
const POINT_STEP: f64 = 12.0;

/// What kind of track a track is, as the preview tells them apart: by its line's number (high-speed lines from
/// 5000, branch lines from 3000, the others below), a station's own tracks having none.
fn kind(tags: &[(&'static str, String)]) -> &'static str {
    let number = tags.iter().find(|(k, _)| *k == "ref").and_then(|(_, v)| v.parse::<u32>().ok());
    match number {
        Some(n) if n >= 5000 => "fast",
        Some(n) if n >= 3000 => "branch",
        Some(_) => "main",
        None if tags.iter().any(|(k, v)| *k == "usage" && v == "branch") => "branch",
        None => "station",
    }
}

pub fn write(dir: &Path, survey: &Survey, net: &Net, summary: &Summary) -> std::io::Result<()> {
    // The terrain thinned to a grid of at most TERRAIN_SIDE samples a side; water as the water's surface, negative
    // heights stay as they are.
    let stride = survey.width.max(survey.depth).div_ceil(TERRAIN_SIDE).max(1);
    let (w, d) = (survey.width.div_ceil(stride), survey.depth.div_ceil(stride));
    let mut ground = Vec::with_capacity(w * d);
    let mut water = Vec::with_capacity(w * d);
    for j in 0..d {
        for i in 0..w {
            let k = (j * stride).min(survey.depth - 1) * survey.width + (i * stride).min(survey.width - 1);
            ground.push(survey.ground[k]);
            water.push(u8::from(survey.surface[k] > survey.ground[k]));
        }
    }
    let lines: Vec<serde_json::Value> = net
        .tracks
        .iter()
        .map(|t| {
            let mut pts: Vec<[i32; 2]> = Vec::new();
            let mut last: Option<[f64; 3]> = None;
            for (i, p) in t.pts.iter().enumerate() {
                let far = last.is_none_or(|l| ((p[0] - l[0]).powi(2) + (p[2] - l[2]).powi(2)).sqrt() >= POINT_STEP);
                if far || i == t.pts.len() - 1 {
                    pts.push([p[0].round() as i32, p[2].round() as i32]);
                    last = Some(*p);
                }
            }
            json!({"kind": kind(&t.tags), "pts": pts})
        })
        .collect();
    let stations: Vec<serde_json::Value> =
        summary.stations.iter().map(|(name, x, y, z)| json!({"name": name, "x": x, "y": y, "z": z})).collect();
    let structures: Vec<serde_json::Value> = summary
        .structures
        .iter()
        .map(|(bridge, len, _, [a, b])| json!({"kind": if *bridge { "bridge" } else { "tunnel" }, "length": len, "from": [a.0, a.1], "to": [b.0, b.1]}))
        .collect();
    let preview = json!({
        "format": "railgen-preview",
        "version": 1,
        "bounds": [survey.min_x, survey.min_z, survey.max_x(), survey.max_z()],
        "sea_level": survey.sea_level,
        "terrain": {"min_x": survey.min_x, "min_z": survey.min_z, "step": survey.step * stride as i32, "width": w, "depth": d,
                    "ground": ground, "water": water},
        "stations": stations,
        "lines": lines,
        "structures": structures,
    });
    std::fs::write(dir.join(FILE_NAME), preview.to_string())
}

//! The network as it is written to `create_rails.json`: tracks as polylines with the nodes they
//! share (switches, joints), signals and stops on them, and station names. The same shape arnis
//! writes from OpenStreetMap, so one importer lays both.

use crate::geom::{block, V2};
use serde_json::{json, Map, Value};
use std::path::Path;

pub const FILE_NAME: &str = "create_rails.json";
/// Distance between the middles of two tracks of a line, in blocks.
pub const TRACK_SPACING: f64 = 5.0;

pub type Tags = Vec<(&'static str, String)>;

pub fn tags(pairs: &[(&'static str, &str)]) -> Tags {
    pairs.iter().map(|&(k, v)| (k, v.to_string())).collect()
}

pub struct Track {
    pub id: u64,
    pub tags: Tags,
    /// The course in travel direction, x, rail height, z.
    pub pts: Vec<[f64; 3]>,
    pub nodes: Vec<(u64, [f64; 3])>,
}

pub struct Feature {
    pub id: u64,
    pub pos: [f64; 3],
    pub tags: Tags,
    pub way: u64,
}

pub struct Station {
    pub id: u64,
    pub at: V2,
    pub name: String,
}

#[derive(Default)]
pub struct Net {
    pub tracks: Vec<Track>,
    pub features: Vec<Feature>,
    pub stations: Vec<Station>,
    next: u64,
}

impl Net {
    pub fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// Adds a track from node `start` to node `end`; returns its index.
    pub fn track(&mut self, tags: Tags, pts: Vec<[f64; 3]>, start: u64, end: u64) -> usize {
        let id = self.id();
        let nodes = vec![(start, pts[0]), (end, *pts.last().unwrap())];
        self.tracks.push(Track { id, tags, pts, nodes });
        self.tracks.len() - 1
    }

    /// Adds one track in several pieces, end to end, joined at nodes of their own; returns the
    /// pieces' indices. The importer gives every such node an anchor, so a piece ends where the
    /// track's bend changes.
    pub fn chain(&mut self, tags: Tags, pieces: Vec<Vec<[f64; 3]>>, start: u64, end: u64) -> Vec<usize> {
        let last = pieces.len() - 1;
        let mut from = start;
        pieces
            .into_iter()
            .enumerate()
            .map(|(i, pts)| {
                let to = if i == last { end } else { self.id() };
                let track = self.track(tags.clone(), pts, from, to);
                from = to;
                track
            })
            .collect()
    }

    /// Marks a point on a track as a node shared with other tracks: a switch.
    pub fn node(&mut self, track: usize, id: u64, pos: [f64; 3]) {
        self.tracks[track].nodes.push((id, pos));
    }

    fn feature(&mut self, track: usize, pos: [f64; 3], tags: Tags) {
        let id = self.id();
        self.tracks[track].nodes.push((id, pos));
        let way = self.tracks[track].id;
        self.features.push(Feature { id, pos, tags, way });
    }

    /// A main signal for trains running the way the track is drawn, or against it.
    pub fn signal(&mut self, track: usize, pos: [f64; 3], backward: bool, function: &str, name: &str) {
        let tags = tags(&[
            ("railway", "signal"),
            ("railway:signal:main", "DE-ESO:ks"),
            ("railway:signal:main:function", function),
            ("railway:signal:direction", if backward { "backward" } else { "forward" }),
            ("railway:signal:position", "right"),
            ("ref", name),
        ]);
        self.feature(track, pos, tags);
    }

    /// Where trains halt at a platform.
    pub fn stop(&mut self, track: usize, pos: [f64; 3], station: &str, platform: &str) {
        let tags = tags(&[
            ("public_transport", "stop_position"),
            ("railway", "stop"),
            ("train", "yes"),
            ("name", station),
            ("local_ref", platform),
        ]);
        self.feature(track, pos, tags);
    }

    pub fn station(&mut self, at: V2, name: &str) {
        let id = self.id();
        self.stations.push(Station { id, at, name: name.to_string() });
    }

    pub fn write(&self, dir: &Path) -> std::io::Result<()> {
        // The true line, to a hundredth of a block: the importer puts its anchors on the blocks.
        let cell = |p: &[f64; 3]| p.map(|v| (v * 100.0).round() / 100.0);
        let map = |t: &Tags| -> Value {
            Value::Object(t.iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<Map<_, _>>())
        };
        let (mut lo, mut hi) = ([i32::MAX; 2], [i32::MIN; 2]);
        let mut tracks = Vec::new();
        for t in &self.tracks {
            let mut pts: Vec<[f64; 3]> = t.pts.iter().map(cell).collect();
            pts.dedup();
            for p in &pts {
                lo = [lo[0].min(block(p[0])), lo[1].min(block(p[2]))];
                hi = [hi[0].max(block(p[0])), hi[1].max(block(p[2]))];
            }
            // Nodes in the order the track passes them.
            let mut nodes: Vec<(f64, u64, [f64; 3])> = t.nodes.iter().map(|(id, p)| (along(&t.pts, p), *id, cell(p))).collect();
            nodes.sort_by(|a, b| a.0.total_cmp(&b.0));
            tracks.push(json!({
                "way": t.id,
                "tags": map(&t.tags),
                "segments": [pts],
                "nodes": nodes.iter().map(|(_, id, p)| json!({"id": id, "x": p[0], "y": p[1], "z": p[2]})).collect::<Vec<_>>(),
            }));
        }
        let features: Vec<Value> = self
            .features
            .iter()
            .map(|f| {
                let p = cell(&f.pos);
                let track = self.tracks.iter().find(|t| t.id == f.way).unwrap();
                let mut order: Vec<(f64, u64)> = track.nodes.iter().map(|(id, p)| (along(&track.pts, p), *id)).collect();
                order.sort_by(|a, b| a.0.total_cmp(&b.0));
                let index = order.iter().position(|&(_, id)| id == f.id).unwrap();
                json!({"id": f.id, "x": p[0], "y": p[1], "z": p[2], "tags": map(&f.tags), "on": [{"way": f.way, "index": index}]})
            })
            .collect();
        let stations: Vec<Value> = self
            .stations
            .iter()
            .map(|s| json!({"id": s.id, "x": block(s.at.x), "z": block(s.at.z), "tags": {"railway": "station", "name": s.name}}))
            .collect();
        let root = json!({
            "format": "arnis-create-rails",
            "version": 1,
            "generator": "railgen",
            // The courses are the tracks' true lines, not the rail blocks of a world.
            "exact": true,
            "scale": 1.0,
            "bbox": {"min_lat": 0.0, "min_lon": 0.0, "max_lat": 0.0, "max_lon": 0.0,
                     "min_x": lo[0], "min_z": lo[1], "max_x": hi[0], "max_z": hi[1]},
            "tracks": tracks,
            "features": features,
            "stations": stations,
        });
        let file = std::io::BufWriter::new(std::fs::File::create(dir.join(FILE_NAME))?);
        serde_json::to_writer(file, &root).map_err(std::io::Error::other)
    }
}

/// How far along a course the point nearest to `p` lies.
pub fn along(pts: &[[f64; 3]], p: &[f64; 3]) -> f64 {
    let (mut best, mut at, mut walked) = (f64::MAX, 0.0, 0.0);
    for w in pts.windows(2) {
        let (a, b) = (V2::new(w[0][0], w[0][2]), V2::new(w[1][0], w[1][2]));
        let ab = b.sub(a);
        let len = ab.len();
        let t = if len < 1e-12 { 0.0 } else { (V2::new(p[0], p[2]).sub(a).dot(ab) / (len * len)).clamp(0.0, 1.0) };
        let d = a.add(ab.scale(t)).sub(V2::new(p[0], p[2])).len();
        if d < best {
            best = d;
            at = walked + t * len;
        }
        walked += len;
    }
    at
}

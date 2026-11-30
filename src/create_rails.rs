//! `--create-rails`: writes `create_rails.json` beside the world, the rail network as arnis
//! laid it, for a Create mod to lay its own track along in game. Create keeps its track graph
//! apart from the blocks, so the track can't be written as blocks; the mod lays it from this.
//!
//! The file holds, in block coordinates:
//! - every track way with its OSM tags, its course as a polyline of rail blocks (`y` is the
//!   block the rail sits in) and the nodes that matter for the network: its ends, nodes it
//!   shares with other tracks (switches, joins) and nodes carrying a feature;
//! - every feature node on a track: signals, switches, buffer stops, crossings, stop
//!   positions, with their tags and the tracks they lie on;
//! - station and halt nodes for naming Create stations.

use crate::coordinate_system::cartesian::XZBBox;
use crate::coordinate_system::geographic::LLBBox;
use crate::element_processing::rail_track::track_cells;
use crate::element_processing::railways::track_level;
use crate::osm_parser::{ProcessedElement, ProcessedNode};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "create_rails.json";
/// Steepest rail ramp, rise over run, while the rails are laid for Create. Create lays track up
/// to 1:4; 1:8 leaves room for the curves between its anchors and stays passable for trains on
/// wet rails. Vanilla rails climb a block every block.
pub const MAX_RAMP_GRADE: f64 = 0.125;

static ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Turns the Create export, and the gentler ramps it needs, on or off for the run.
pub fn set_enabled(on: bool) {
    ENABLED.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the rails this run are laid for Create to lay its own track along.
pub fn enabled() -> bool {
    ENABLED.load(std::sync::atomic::Ordering::Relaxed)
}

/// The steepest ramp rails may take this run, when it is less than a block a block.
pub fn max_ramp_grade() -> Option<f64> {
    ENABLED
        .load(std::sync::atomic::Ordering::Relaxed)
        .then_some(MAX_RAMP_GRADE)
}

const FORMAT: &str = "arnis-create-rails";
const VERSION: u32 = 1;
/// How far, in blocks, the written polyline may stray sideways from the laid rail blocks.
const SIMPLIFY_TOLERANCE: f64 = 1.5;
/// How much more a block of height counts than one sideways while simplifying: the track is
/// laid at the polyline's height, so a block off there puts it into the ballast.
const HEIGHT_WEIGHT: f64 = 8.0;

/// What the export needs of the elements, taken before they are dropped.
pub struct Plan {
    tracks: Vec<TrackPlan>,
    features: BTreeMap<u64, FeaturePlan>,
    stations: Vec<Station>,
    llbbox: LLBBox,
    xzbbox: XZBBox,
    scale: f64,
}

struct TrackPlan {
    way: u64,
    tags: BTreeMap<String, String>,
    cells: Vec<(i32, i32)>,
    /// Nodes worth writing, with the cell each lies on.
    nodes: Vec<(u64, usize)>,
}

struct FeaturePlan {
    tags: BTreeMap<String, String>,
    x: i32,
    z: i32,
    /// The tracks the node lies on, with its index in their node lists.
    on: Vec<(u64, usize)>,
}

/// Whether a node is something the Create network needs to know about.
fn is_feature(tags: &HashMap<String, String>) -> bool {
    let railway = tags.get("railway").map(String::as_str);
    matches!(
        railway,
        Some(
            "signal"
                | "switch"
                | "railway_crossing"
                | "buffer_stop"
                | "derail"
                | "level_crossing"
                | "crossing"
                | "stop"
        )
    ) || tags.get("public_transport").map(String::as_str) == Some("stop_position")
}

fn sorted(tags: &HashMap<String, String>) -> BTreeMap<String, String> {
    tags.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

impl Plan {
    pub fn build(
        elements: &[ProcessedElement],
        llbbox: &LLBBox,
        xzbbox: &XZBBox,
        scale: f64,
    ) -> Self {
        let ways: Vec<_> = elements
            .iter()
            .filter_map(|e| match e {
                ProcessedElement::Way(w) if track_level(w).is_some() => Some(w),
                _ => None,
            })
            .collect();
        // How many tracks each node is on; a node on two is a join or a switch.
        let mut uses: HashMap<u64, u32> = HashMap::new();
        for way in &ways {
            let mut ids: Vec<u64> = way.nodes.iter().map(|n| n.id).collect();
            ids.sort_unstable();
            ids.dedup();
            for id in ids {
                *uses.entry(id).or_default() += 1;
            }
        }

        let mut tracks = Vec::with_capacity(ways.len());
        let mut features: BTreeMap<u64, FeaturePlan> = BTreeMap::new();
        for way in ways {
            let (cells, node_cells) = track_cells(way);
            if cells.is_empty() {
                continue;
            }
            let last = way.nodes.len() - 1;
            let mut nodes = Vec::new();
            for (i, node) in way.nodes.iter().enumerate() {
                let feature = is_feature(&node.tags);
                if i == 0 || i == last || feature || uses.get(&node.id).copied() > Some(1) {
                    nodes.push((node.id, node_cells[i]));
                }
                if feature {
                    features
                        .entry(node.id)
                        .or_insert_with(|| feature_of(node))
                        .on
                        .push((way.id, i));
                }
            }
            tracks.push(TrackPlan {
                way: way.id,
                tags: sorted(&way.tags),
                cells,
                nodes,
            });
        }

        let stations = elements
            .iter()
            .filter_map(|e| match e {
                ProcessedElement::Node(n) => Some(n),
                _ => None,
            })
            .filter(|n| {
                matches!(
                    n.tags.get("railway").map(String::as_str),
                    Some("station" | "halt")
                ) || n.tags.get("public_transport").map(String::as_str) == Some("station")
            })
            .map(|n| Station {
                id: n.id,
                x: n.x,
                z: n.z,
                tags: sorted(&n.tags),
            })
            .collect();

        Self {
            tracks,
            features,
            stations,
            llbbox: *llbbox,
            xzbbox: xzbbox.clone(),
            scale,
        }
    }

    /// Writes the file into `world_dir`, reading each rail block's height from `rail_y`.
    /// Returns where it went and how many tracks it holds.
    pub fn write(
        &self,
        world_dir: &Path,
        rail_y: impl Fn(u64, i32, i32) -> Option<i32>,
    ) -> std::io::Result<(PathBuf, usize)> {
        let export = self.export(rail_y);
        let path = world_dir.join(FILE_NAME);
        let file = std::io::BufWriter::new(std::fs::File::create(&path)?);
        serde_json::to_writer(file, &export).map_err(std::io::Error::other)?;
        Ok((path, export.tracks.len()))
    }

    fn export(&self, rail_y: impl Fn(u64, i32, i32) -> Option<i32>) -> Export {
        let mut tracks = Vec::new();
        for plan in &self.tracks {
            let ys: Vec<Option<i32>> = plan
                .cells
                .iter()
                .map(|&(x, z)| rail_y(plan.way, x, z))
                .collect();
            // Runs of cells that got a rail; outside the area there is none.
            let mut segments = Vec::new();
            let mut run: Vec<[i32; 3]> = Vec::new();
            for (&(x, z), y) in plan.cells.iter().zip(&ys) {
                match y {
                    Some(y) => run.push([x, *y, z]),
                    None if !run.is_empty() => segments.push(simplify(&std::mem::take(&mut run))),
                    None => {}
                }
            }
            if !run.is_empty() {
                segments.push(simplify(&run));
            }
            if segments.is_empty() {
                continue;
            }
            let nodes = plan
                .nodes
                .iter()
                .filter_map(|&(id, cell)| {
                    let (x, z) = plan.cells[cell];
                    ys[cell].map(|y| TrackNode { id, x, y, z })
                })
                .collect();
            tracks.push(Track {
                way: plan.way,
                tags: plan.tags.clone(),
                segments,
                nodes,
            });
        }

        let features = self
            .features
            .iter()
            .filter_map(|(&id, f)| {
                // The height of the first track under the node that has a rail there.
                let y = f.on.iter().find_map(|&(way, _)| rail_y(way, f.x, f.z))?;
                Some(Feature {
                    id,
                    x: f.x,
                    y,
                    z: f.z,
                    tags: f.tags.clone(),
                    on: f
                        .on
                        .iter()
                        .map(|&(way, index)| OnTrack { way, index })
                        .collect(),
                })
            })
            .collect();

        Export {
            format: FORMAT,
            version: VERSION,
            scale: self.scale,
            bbox: Bounds {
                min_lat: self.llbbox.min().lat(),
                min_lon: self.llbbox.min().lng(),
                max_lat: self.llbbox.max().lat(),
                max_lon: self.llbbox.max().lng(),
                min_x: self.xzbbox.min_x(),
                min_z: self.xzbbox.min_z(),
                max_x: self.xzbbox.max_x(),
                max_z: self.xzbbox.max_z(),
            },
            tracks,
            features,
            stations: self.stations.clone(),
        }
    }
}

fn feature_of(node: &ProcessedNode) -> FeaturePlan {
    FeaturePlan {
        tags: sorted(&node.tags),
        x: node.x,
        z: node.z,
        on: Vec::new(),
    }
}

/// Douglas-Peucker in three dimensions: the fewest points that keep within the tolerance
/// of every rail block, so straights become two points and curves and grades keep their shape.
fn simplify(points: &[[i32; 3]]) -> Vec<[i32; 3]> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0, points.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let (mut far, mut dist) = (0, 0.0);
        for i in a + 1..b {
            let d = distance_to_segment(points[i], points[a], points[b]);
            if d > dist {
                (far, dist) = (i, d);
            }
        }
        if dist > SIMPLIFY_TOLERANCE {
            keep[far] = true;
            stack.push((a, far));
            stack.push((far, b));
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(p, k)| k.then_some(*p))
        .collect()
}

fn distance_to_segment(p: [i32; 3], a: [i32; 3], b: [i32; 3]) -> f64 {
    let f = |v: [i32; 3]| [v[0] as f64, v[1] as f64 * HEIGHT_WEIGHT, v[2] as f64];
    let (p, a, b) = (f(p), f(a), f(b));
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let ap = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
    let len2 = ab.iter().map(|c| c * c).sum::<f64>();
    let t = if len2 == 0.0 {
        0.0
    } else {
        ((ap[0] * ab[0] + ap[1] * ab[1] + ap[2] * ab[2]) / len2).clamp(0.0, 1.0)
    };
    let d = [ap[0] - t * ab[0], ap[1] - t * ab[1], ap[2] - t * ab[2]];
    d.iter().map(|c| c * c).sum::<f64>().sqrt()
}

#[derive(Serialize)]
struct Export {
    format: &'static str,
    version: u32,
    /// Blocks per metre.
    scale: f64,
    bbox: Bounds,
    tracks: Vec<Track>,
    features: Vec<Feature>,
    stations: Vec<Station>,
}

#[derive(Serialize)]
struct Bounds {
    min_lat: f64,
    min_lon: f64,
    max_lat: f64,
    max_lon: f64,
    min_x: i32,
    min_z: i32,
    max_x: i32,
    max_z: i32,
}

#[derive(Serialize)]
struct Track {
    /// The OSM way id.
    way: u64,
    tags: BTreeMap<String, String>,
    /// The track's course as [x, y, z] rail blocks, one list per stretch inside the area.
    segments: Vec<Vec<[i32; 3]>>,
    /// Ends, nodes shared with other tracks and feature nodes, in way order.
    nodes: Vec<TrackNode>,
}

#[derive(Serialize)]
struct TrackNode {
    id: u64,
    x: i32,
    y: i32,
    z: i32,
}

#[derive(Serialize)]
struct Feature {
    id: u64,
    x: i32,
    y: i32,
    z: i32,
    tags: BTreeMap<String, String>,
    /// The tracks the node lies on and its index in each way's node list, which gives the
    /// direction `railway:signal:direction=forward` refers to.
    on: Vec<OnTrack>,
}

#[derive(Serialize)]
struct OnTrack {
    way: u64,
    index: usize,
}

#[derive(Serialize, Clone)]
struct Station {
    id: u64,
    x: i32,
    z: i32,
    tags: BTreeMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osm_parser::ProcessedWay;

    fn node(id: u64, x: i32, z: i32, tags: &[(&str, &str)]) -> ProcessedNode {
        ProcessedNode {
            id,
            x,
            z,
            tags: tags
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    fn rail(id: u64, nodes: Vec<ProcessedNode>) -> ProcessedElement {
        ProcessedElement::Way(ProcessedWay {
            id,
            nodes,
            tags: [("railway".to_string(), "rail".to_string())].into(),
        })
    }

    #[test]
    fn straight_track_keeps_its_ends_and_grade_changes() {
        let pts: Vec<[i32; 3]> = (0..20)
            .map(|x| [x, if x < 10 { 64 } else { 64 + (x - 10) }, 0])
            .collect();
        let out = simplify(&pts);
        assert_eq!(out.first(), Some(&[0, 64, 0]));
        assert_eq!(out.last(), Some(&[19, 73, 0]));
        assert!(out.len() <= 4, "{out:?}");
    }

    #[test]
    fn exports_switch_signal_and_heights() {
        let signal = [
            ("railway", "signal"),
            ("railway:signal:main", "DE-ESO:ks"),
            ("railway:signal:direction", "forward"),
        ];
        let elements = vec![
            rail(
                1,
                vec![
                    node(10, 0, 0, &[]),
                    node(11, 20, 0, &signal),
                    node(12, 40, 0, &[("railway", "switch")]),
                    node(13, 60, 0, &[]),
                ],
            ),
            rail(
                2,
                vec![
                    node(12, 40, 0, &[("railway", "switch")]),
                    node(20, 60, 20, &[]),
                ],
            ),
        ];
        let llbbox = LLBBox::new(50.9, 11.0, 51.0, 11.1).unwrap();
        let xzbbox = XZBBox::rect_from_xz_lengths(100.0, 100.0).unwrap();
        let plan = Plan::build(&elements, &llbbox, &xzbbox, 1.0);
        let export = plan.export(|_, x, _| (x <= 60).then_some(65));

        assert_eq!(export.tracks.len(), 2);
        let main = &export.tracks[0];
        let ids: Vec<u64> = main.nodes.iter().map(|n| n.id).collect();
        assert_eq!(ids, vec![10, 11, 12, 13]);
        assert_eq!(main.segments, vec![vec![[0, 65, 0], [60, 65, 0]]]);
        assert!(main.nodes.iter().all(|n| n.y == 65));

        let switch = export.features.iter().find(|f| f.id == 12).unwrap();
        assert_eq!(switch.on.len(), 2);
        let sig = export.features.iter().find(|f| f.id == 11).unwrap();
        assert_eq!(sig.on[0].way, 1);
        assert_eq!(sig.on[0].index, 1);
        assert_eq!(sig.tags["railway:signal:main"], "DE-ESO:ks");
    }
}

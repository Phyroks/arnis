//! The datapack `railgen_terrain`: Minecraft's "large biomes" terrain with mountains taller and the world higher to
//! make room for them, built from the vanilla files of the server's own Minecraft jar (a port of
//! railgen/terrain/make_datapack.py, so no Python is needed where worlds are generated).

use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;

/// The world's bottom and height, and where terrain is faded out below its top.
const MIN_Y: i64 = -64;
const HEIGHT: i64 = 768;
const TOP_SLIDE: (i64, i64) = (624, 640);
/// Terrain height comes from `offset`: +1 is 128 blocks. Above an offset of about y 100 it is stretched by this
/// factor where the land is little eroded (the mountain ranges), not at all from moderate erosion on.
const STRETCH: f64 = 3.0;
const MOUNTAIN_EROSION: [(f64, f64); 4] = [(-1.0, 1.0), (-0.45, 1.0), (-0.2, 0.0), (1.0, 0.0)];

pub const NAME: &str = "railgen_terrain";
const VANILLA: &str = "data/minecraft/";

/// Writes the pack into `out` (a world's `datapacks/railgen_terrain`) from the Minecraft jar `jar`.
pub fn write(jar: &Path, out: &Path) -> Result<(), String> {
    let file = std::fs::File::open(jar).map_err(|e| format!("{}: {e}", jar.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("{}: {e}", jar.display()))?;
    let mut read = |path: &str| -> Result<Value, String> {
        let mut text = String::new();
        zip.by_name(path).map_err(|e| format!("{path} in {}: {e}", jar.display()))?.read_to_string(&mut text).map_err(|e| e.to_string())?;
        serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))
    };
    // The data format of the jar's version: a pack of another one is refused or misread.
    let pack = &read("version.json")?["pack_version"];
    let pack_format = pack.get("data").unwrap_or(pack).as_i64().ok_or("version.json has no data pack format")?;

    let mut dimension = read(&format!("{VANILLA}dimension_type/overworld.json"))?;
    dimension["height"] = json!(HEIGHT);
    dimension["logical_height"] = json!(HEIGHT);
    dimension["min_y"] = json!(MIN_Y);

    let mut settings = read(&format!("{VANILLA}worldgen/noise_settings/large_biomes.json"))?;
    settings["noise"]["height"] = json!(HEIGHT);
    settings["noise"]["min_y"] = json!(MIN_Y);
    let slides = move_top_slide(&mut settings);
    if slides != 2 {
        return Err(format!("expected the top slide in two places of the noise router, found {slides}"));
    }

    let depth_path = format!("{VANILLA}worldgen/density_function/overworld_large_biomes/depth.json");
    let mut depth = read(&depth_path)?;
    let offset = depth["argument2"].clone();
    if offset != json!("minecraft:overworld_large_biomes/offset") {
        return Err(format!("depth no longer adds the offset as expected: {offset}"));
    }
    let stretch_from = (100 - MIN_Y) as f64 / 128.0 - 1.5;
    let mountains = json!({
        "type": "minecraft:spline",
        "spline": {
            "coordinate": "minecraft:overworld_large_biomes/erosion",
            "points": MOUNTAIN_EROSION.iter().map(|&(location, value)| json!({"location": location, "value": value, "derivative": 0.0})).collect::<Vec<_>>(),
        },
    });
    depth["argument2"] = json!({
        "type": "minecraft:add",
        "argument1": offset,
        "argument2": {
            "type": "minecraft:mul",
            "argument1": {"type": "minecraft:mul", "argument1": STRETCH - 1.0, "argument2": mountains},
            "argument2": {
                "type": "minecraft:max",
                "argument1": {"type": "minecraft:add", "argument1": offset, "argument2": -stretch_from},
                "argument2": 0.0,
            },
        },
    });

    let put = |path: &str, value: &Value| -> Result<(), String> {
        let target = out.join(path);
        std::fs::create_dir_all(target.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&target, serde_json::to_string_pretty(value).unwrap()).map_err(|e| format!("{}: {e}", target.display()))
    };
    put(&format!("{VANILLA}dimension_type/overworld.json"), &dimension)?;
    put(&format!("{VANILLA}worldgen/noise_settings/large_biomes.json"), &settings)?;
    put(&depth_path, &depth)?;
    put("pack.mcmeta", &json!({"pack": {"pack_format": pack_format, "description": "railgen terrain: large biomes with taller mountains"}}))
}

/// Moves the gradient that fades terrain out at the top up to the new top; returns how often.
fn move_top_slide(node: &mut Value) -> usize {
    match node {
        Value::Object(map) => {
            let mut moved = 0;
            if map.get("type") == Some(&json!("minecraft:y_clamped_gradient"))
                && map.get("from_y") == Some(&json!(240))
                && map.get("to_y") == Some(&json!(256))
            {
                map.insert("from_y".into(), json!(TOP_SLIDE.0));
                map.insert("to_y".into(), json!(TOP_SLIDE.1));
                moved += 1;
            }
            moved + map.values_mut().map(move_top_slide).sum::<usize>()
        }
        Value::Array(list) => list.iter_mut().map(move_top_slide).sum(),
        _ => 0,
    }
}

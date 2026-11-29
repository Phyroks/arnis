//! `--java-version 1.20.1`: writes the Java world for Minecraft 1.20.1 (DataVersion 3465), the
//! version Create 6 and its add-ons run on. Arnis builds the world as for the current game and
//! each chunk is taken back to 1.20.1 as it is written:
//!
//! - blocks 1.20.1 doesn't know become the nearest block it does, and properties it doesn't
//!   know are dropped, checked against the game's own block report
//!   (`assets/minecraft/java_1_20_1.json`, from the 1.20.1 server's `--reports`);
//! - items go back from components (1.20.5+) to `Count` and `tag`;
//! - banners go back to pattern codes, block entities and entities 1.20.1 lacks are dropped;
//! - `level.dat`, the map files and the chunks carry 1.20.1's DataVersion.
//!
//! The extras that need a newer game (data pack, resource pack, moving vehicles) are switched
//! off in `args::apply_java_target`.

use fastnbt::{LongArray, Value};
use once_cell::sync::Lazy;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

pub const DATA_VERSION: i32 = 3465;
pub const VERSION_NAME: &str = "1.20.1";

static ENABLED: AtomicBool = AtomicBool::new(false);

/// Turns the 1.20.1 output on or off for the run.
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

struct Registry {
    blocks: HashMap<String, HashMap<String, Vec<String>>>,
    items: HashSet<String>,
    entities: HashSet<String>,
    block_entities: HashSet<String>,
}

static REGISTRY: Lazy<Registry> = Lazy::new(|| {
    #[derive(serde::Deserialize)]
    struct Raw {
        blocks: HashMap<String, HashMap<String, Vec<String>>>,
        items: Vec<String>,
        entities: Vec<String>,
        block_entities: Vec<String>,
    }
    let raw: Raw = serde_json::from_str(include_str!("../../assets/minecraft/java_1_20_1.json"))
        .expect("bundled 1.20.1 registry parses");
    Registry {
        blocks: raw.blocks,
        items: raw.items.into_iter().collect(),
        entities: raw.entities.into_iter().collect(),
        block_entities: raw.block_entities.into_iter().collect(),
    }
});

/// Blocks replaced because 1.20.1 lacks them, with how often, for the summary.
static REPLACED: Lazy<Mutex<HashMap<String, (String, usize)>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

/// What was replaced, most frequent first, as "old -> new (count)".
pub fn replacement_summary() -> Vec<String> {
    let map = REPLACED.lock().map(|m| m.clone()).unwrap_or_default();
    let mut list: Vec<_> = map.into_iter().collect();
    list.sort_by(|a, b| b.1 .1.cmp(&a.1 .1).then(a.0.cmp(&b.0)));
    list.into_iter()
        .map(|(old, (new, n))| format!("{old} -> {new} ({n} section palettes)"))
        .collect()
}

/// Renamed since 1.20.1: same block, new name.
const RENAMED: &[(&str, &str)] = &[("short_grass", "grass"), ("iron_chain", "chain")];

/// Whole names with no rule that fits them.
const REPLACEMENTS: &[(&str, &str)] = &[
    ("creaking_heart", "birch_log"),
    ("pale_moss_block", "moss_block"),
    ("pale_moss_carpet", "moss_carpet"),
    ("pale_hanging_moss", "air"),
    ("resin_block", "orange_terracotta"),
    ("resin_clump", "air"),
    ("chiseled_tuff", "chiseled_stone_bricks"),
    ("chiseled_tuff_bricks", "chiseled_stone_bricks"),
    ("chiseled_resin_bricks", "chiseled_red_sandstone"),
    ("crafter", "dropper"),
    ("trial_spawner", "spawner"),
    ("vault", "spawner"),
    ("heavy_core", "air"),
    ("bush", "fern"),
    ("firefly_bush", "fern"),
    ("leaf_litter", "air"),
    ("wildflowers", "dandelion"),
    ("cactus_flower", "air"),
    ("short_dry_grass", "dead_bush"),
    ("tall_dry_grass", "dead_bush"),
    ("dried_ghast", "air"),
    ("copper_torch", "torch"),
    ("copper_wall_torch", "wall_torch"),
];

/// Parts of a name swapped for one 1.20.1 knows, tried in order.
const PART_SWAPS: &[(&str, &str)] = &[
    ("pale_oak", "birch"),
    ("tuff_bricks", "stone_bricks"),
    ("tuff_brick", "stone_brick"),
    ("polished_tuff", "polished_andesite"),
    ("tuff_", "andesite_"),
    ("resin_bricks", "bricks"),
    ("resin_brick", "brick"),
    ("chiseled_copper", "cut_copper"),
    ("copper_grate", "cut_copper"),
    ("copper_bulb", "redstone_lamp"),
    ("copper_door", "iron_door"),
    ("copper_trapdoor", "iron_trapdoor"),
    ("copper_chain", "chain"),
    ("copper_bars", "iron_bars"),
    ("copper_lantern", "lantern"),
    ("copper_chest", "chest"),
    ("copper_golem_statue", "air"),
    ("shelf", "bookshelf"),
];

/// Prefixes for the ages of copper, dropped when the block underneath has none.
const COPPER_AGES: &[&str] = &["waxed_", "exposed_", "weathered_", "oxidized_"];

fn known(name: &str) -> bool {
    REGISTRY.blocks.contains_key(name)
}

/// The 1.20.1 block for a block name without its namespace.
fn block_name(name: &str) -> String {
    if known(name) {
        return name.to_string();
    }
    if let Some((_, new)) = RENAMED.iter().find(|(old, _)| *old == name) {
        return new.to_string();
    }
    if let Some((_, new)) = REPLACEMENTS.iter().find(|(old, _)| *old == name) {
        return new.to_string();
    }
    let mut swapped = name.to_string();
    for (from, to) in PART_SWAPS {
        swapped = swapped.replace(from, to);
    }
    if known(&swapped) {
        return swapped;
    }
    let mut bare = swapped.as_str();
    while let Some(rest) = COPPER_AGES.iter().find_map(|p| bare.strip_prefix(p)) {
        bare = rest;
        if known(bare) {
            return bare.to_string();
        }
    }
    // Nothing alike: small things vanish, anything else is built in stone.
    const SMALL: &[&str] = &[
        "carpet", "flower", "grass", "torch", "lantern", "button", "plate", "sign", "sapling",
        "petals", "vine", "moss", "candle", "rail", "bars", "chain", "pane",
    ];
    if SMALL.iter().any(|s| name.contains(s)) {
        "air".to_string()
    } else {
        "stone".to_string()
    }
}

/// Takes a palette entry `{Name, Properties}` back to 1.20.1.
fn downgrade_block_state(entry: &mut HashMap<String, Value>) {
    let Some(Value::String(full)) = entry.get("Name") else {
        return;
    };
    let Some(name) = full.strip_prefix("minecraft:") else {
        return; // A modded block is the mod's business.
    };
    let new = block_name(name);
    if new != name {
        if let Ok(mut map) = REPLACED.lock() {
            map.entry(name.to_string()).or_insert((new.clone(), 0)).1 += 1;
        }
        entry.insert(
            "Name".to_string(),
            Value::String(format!("minecraft:{new}")),
        );
    }
    let allowed = REGISTRY.blocks.get(&new);
    let remove = match entry.get_mut("Properties") {
        Some(Value::Compound(props)) => {
            props.retain(|key, value| {
                let Value::String(value) = value else {
                    return false;
                };
                allowed
                    .and_then(|a| a.get(key))
                    .is_some_and(|values| values.contains(value))
            });
            props.is_empty()
        }
        _ => false,
    };
    if remove {
        entry.remove("Properties");
    }
}

/// Bits a block palette of `len` entries packs each index in.
fn block_bits(len: usize) -> u32 {
    ceil_log2(len).max(4)
}

fn ceil_log2(len: usize) -> u32 {
    if len <= 1 {
        0
    } else {
        usize::BITS - (len - 1).leading_zeros()
    }
}

fn unpack(data: &[i64], bits: u32, count: usize) -> Vec<usize> {
    let per_long = (64 / bits) as usize;
    let mask = (1u64 << bits) - 1;
    (0..count)
        .map(|i| {
            let word = data.get(i / per_long).copied().unwrap_or(0) as u64;
            ((word >> ((i % per_long) as u32 * bits)) & mask) as usize
        })
        .collect()
}

fn pack(indices: &[usize], bits: u32) -> Vec<i64> {
    let per_long = (64 / bits) as usize;
    let mut out = vec![0i64; indices.len().div_ceil(per_long)];
    for (i, &v) in indices.iter().enumerate() {
        out[i / per_long] |= ((v as u64) << ((i % per_long) as u32 * bits)) as i64;
    }
    out
}

/// Merges palette entries that became the same, so no state is listed twice.
fn dedup_palette(
    container: &mut HashMap<String, Value>,
    count: usize,
    bits_for: impl Fn(usize) -> u32,
) {
    let Some(Value::List(palette)) = container.get("palette") else {
        return;
    };
    let mut unique: Vec<Value> = Vec::with_capacity(palette.len());
    let mut remap = Vec::with_capacity(palette.len());
    for entry in palette {
        let at = unique.iter().position(|u| u == entry).unwrap_or_else(|| {
            unique.push(entry.clone());
            unique.len() - 1
        });
        remap.push(at);
    }
    if unique.len() == palette.len() {
        return;
    }
    let old_bits = bits_for(palette.len());
    let indices: Vec<usize> = match container.get("data") {
        Some(Value::LongArray(data)) => unpack(data, old_bits, count),
        _ => vec![0; count],
    };
    container.insert("palette".to_string(), Value::List(unique.clone()));
    if unique.len() == 1 {
        container.remove("data");
        return;
    }
    let indices: Vec<usize> = indices
        .into_iter()
        .map(|i| remap.get(i).copied().unwrap_or(0))
        .collect();
    let new_bits = bits_for(unique.len());
    container.insert(
        "data".to_string(),
        Value::LongArray(LongArray::new(pack(&indices, new_bits))),
    );
}

/// Biomes added since 1.20.1.
fn biome_name(name: &str) -> &str {
    match name {
        "minecraft:pale_garden" => "minecraft:dark_forest",
        other => other,
    }
}

/// Takes a whole chunk compound, as written to the region file, back to 1.20.1.
pub fn downgrade_chunk(chunk: &mut HashMap<String, Value>) {
    chunk.insert("DataVersion".to_string(), Value::Int(DATA_VERSION));
    if let Some(Value::List(sections)) = chunk.get_mut("sections") {
        for section in sections {
            let Value::Compound(section) = section else {
                continue;
            };
            if let Some(Value::Compound(states)) = section.get_mut("block_states") {
                if let Some(Value::List(palette)) = states.get_mut("palette") {
                    for entry in palette.iter_mut() {
                        if let Value::Compound(entry) = entry {
                            downgrade_block_state(entry);
                        }
                    }
                }
                dedup_palette(states, 4096, block_bits);
            }
            if let Some(Value::Compound(biomes)) = section.get_mut("biomes") {
                if let Some(Value::List(palette)) = biomes.get_mut("palette") {
                    for entry in palette.iter_mut() {
                        if let Value::String(name) = entry {
                            *name = biome_name(name).to_string();
                        }
                    }
                }
                dedup_palette(biomes, 64, ceil_log2);
            }
        }
    }
    if let Some(Value::List(list)) = chunk.get_mut("block_entities") {
        list.retain_mut(|be| match be {
            Value::Compound(be) => downgrade_block_entity(be),
            _ => false,
        });
    }
    if let Some(Value::List(list)) = chunk.get_mut("entities") {
        list.retain_mut(|e| match e {
            Value::Compound(e) => downgrade_entity(e),
            _ => false,
        });
    }
}

fn id_of(map: &HashMap<String, Value>) -> Option<&str> {
    match map.get("id") {
        Some(Value::String(id)) => Some(id.strip_prefix("minecraft:").unwrap_or(id)),
        _ => None,
    }
}

/// False when 1.20.1 has no such block entity.
fn downgrade_block_entity(be: &mut HashMap<String, Value>) -> bool {
    let Some(id) = id_of(be).map(str::to_string) else {
        return false;
    };
    if !REGISTRY.block_entities.contains(&id) {
        return false;
    }
    if id == "banner" {
        downgrade_banner(be);
    }
    be.remove("components");
    downgrade_item_list(be, "Items");
    true
}

/// False when 1.20.1 has no such entity, or it only shows an item 1.20.1 can't.
fn downgrade_entity(entity: &mut HashMap<String, Value>) -> bool {
    let Some(id) = id_of(entity).map(str::to_string) else {
        return false;
    };
    if !REGISTRY.entities.contains(&id) {
        return false;
    }
    if let Some(Value::Compound(state)) = entity.get_mut("block_state") {
        downgrade_block_state(state);
    }
    // An item display is there for its item; a frame stays when its item goes.
    for key in ["Item", "item"] {
        if let Some(Value::Compound(item)) = entity.get_mut(key) {
            if !downgrade_item(item) {
                entity.remove(key);
                if id == "item_display" {
                    return false;
                }
            }
        }
    }
    for key in ["HandItems", "ArmorItems", "Items"] {
        downgrade_item_list(entity, key);
    }
    if let Some(Value::List(passengers)) = entity.get_mut("Passengers") {
        passengers.retain_mut(|p| match p {
            Value::Compound(p) => downgrade_entity(p),
            _ => false,
        });
    }
    true
}

fn downgrade_item_list(owner: &mut HashMap<String, Value>, key: &str) {
    if let Some(Value::List(items)) = owner.get_mut(key) {
        for item in items.iter_mut() {
            if let Value::Compound(map) = item {
                // An empty compound keeps a hand or armour slot in its place.
                if map.is_empty() || !downgrade_item(map) {
                    map.clear();
                }
            }
        }
        if key == "Items" {
            items.retain(|i| !matches!(i, Value::Compound(m) if m.is_empty()));
        }
    }
}

/// Takes an item stack from components back to `Count` and `tag`. False when 1.20.1 can't
/// show it: an item it lacks, or one drawn by a resource pack's model.
pub fn downgrade_item(item: &mut HashMap<String, Value>) -> bool {
    let Some(id) = id_of(item).map(str::to_string) else {
        return false;
    };
    if !REGISTRY.items.contains(&id) {
        return false;
    }
    let count = match item.remove("count") {
        Some(Value::Int(n)) => n.clamp(1, 127) as i8,
        Some(Value::Byte(n)) => n,
        _ => match item.get("Count") {
            Some(Value::Byte(n)) => *n,
            _ => 1,
        },
    };
    item.insert("Count".to_string(), Value::Byte(count));
    let mut tag = match item.remove("tag") {
        Some(Value::Compound(tag)) => tag,
        _ => HashMap::new(),
    };
    if let Some(Value::Compound(components)) = item.remove("components") {
        for (key, value) in components {
            match (key.trim_start_matches("minecraft:"), value) {
                ("item_model" | "custom_model_data", _) => return false,
                ("map_id", v) => {
                    tag.insert("map".to_string(), v);
                }
                ("damage", v) => {
                    tag.insert("Damage".to_string(), v);
                }
                ("dyed_color", v) => {
                    let rgb = match v {
                        Value::Compound(c) => c.get("rgb").cloned(),
                        other => Some(other),
                    };
                    if let Some(rgb) = rgb {
                        display(&mut tag).insert("color".to_string(), rgb);
                    }
                }
                ("custom_name", Value::String(name)) => {
                    let json = if name.starts_with('{') || name.starts_with('"') {
                        name
                    } else {
                        serde_json::to_string(&name).unwrap_or_default()
                    };
                    display(&mut tag).insert("Name".to_string(), Value::String(json));
                }
                _ => {}
            }
        }
    }
    if !tag.is_empty() {
        item.insert("tag".to_string(), Value::Compound(tag));
    }
    true
}

fn display(tag: &mut HashMap<String, Value>) -> &mut HashMap<String, Value> {
    let entry = tag
        .entry("display".to_string())
        .or_insert_with(|| Value::Compound(HashMap::new()));
    if !matches!(entry, Value::Compound(_)) {
        *entry = Value::Compound(HashMap::new());
    }
    match entry {
        Value::Compound(map) => map,
        _ => unreachable!(),
    }
}

/// 1.20.1 names banner patterns by code and colours by number.
fn downgrade_banner(be: &mut HashMap<String, Value>) {
    let Some(Value::List(patterns)) = be.remove("patterns") else {
        return;
    };
    let old: Vec<Value> = patterns
        .into_iter()
        .filter_map(|p| {
            let Value::Compound(p) = p else { return None };
            let pattern = match p.get("pattern") {
                Some(Value::String(s)) => pattern_code(s.trim_start_matches("minecraft:"))?,
                _ => return None,
            };
            let color = match p.get("color") {
                Some(Value::String(s)) => dye_index(s)?,
                _ => return None,
            };
            Some(Value::Compound(HashMap::from([
                ("Pattern".to_string(), Value::String(pattern.to_string())),
                ("Color".to_string(), Value::Int(color)),
            ])))
        })
        .collect();
    if !old.is_empty() {
        be.insert("Patterns".to_string(), Value::List(old));
    }
}

fn pattern_code(name: &str) -> Option<&'static str> {
    Some(match name {
        "base" => "b",
        "square_bottom_left" => "bl",
        "square_bottom_right" => "br",
        "square_top_left" => "tl",
        "square_top_right" => "tr",
        "stripe_bottom" => "bs",
        "stripe_top" => "ts",
        "stripe_left" => "ls",
        "stripe_right" => "rs",
        "stripe_center" => "cs",
        "stripe_middle" => "ms",
        "stripe_downright" => "drs",
        "stripe_downleft" => "dls",
        "small_stripes" => "ss",
        "cross" => "cr",
        "straight_cross" => "sc",
        "triangle_bottom" => "bt",
        "triangle_top" => "tt",
        "triangles_bottom" => "bts",
        "triangles_top" => "tts",
        "diagonal_left" => "ld",
        "diagonal_up_right" => "rd",
        "diagonal_up_left" => "lud",
        "diagonal_right" => "rud",
        "circle" => "mc",
        "rhombus" => "mr",
        "half_vertical" => "vh",
        "half_horizontal" => "hh",
        "half_vertical_right" => "vhr",
        "half_horizontal_bottom" => "hhb",
        "border" => "bo",
        "curly_border" => "cbo",
        "gradient" => "gra",
        "gradient_up" => "gru",
        "bricks" => "bri",
        "globe" => "glb",
        "creeper" => "cre",
        "skull" => "sku",
        "flower" => "flo",
        "mojang" => "moj",
        "piglin" => "pig",
        _ => return None,
    })
}

fn dye_index(color: &str) -> Option<i32> {
    const DYES: [&str; 16] = [
        "white",
        "orange",
        "magenta",
        "light_blue",
        "yellow",
        "lime",
        "pink",
        "gray",
        "light_gray",
        "cyan",
        "purple",
        "blue",
        "brown",
        "green",
        "red",
        "black",
    ];
    DYES.iter().position(|d| *d == color).map(|i| i as i32)
}

/// Gives `level.dat`, the map files and the untouched template region 1.20.1's version, once
/// everything else has written to them.
pub fn finish_world(world: &Path) -> Result<(), String> {
    crate::world_utils::edit_level_dat(world, |data| {
        data.insert("DataVersion".to_string(), Value::Int(DATA_VERSION));
        data.insert(
            "Version".to_string(),
            Value::Compound(HashMap::from([
                ("Id".to_string(), Value::Int(DATA_VERSION)),
                ("Name".to_string(), Value::String(VERSION_NAME.to_string())),
                ("Series".to_string(), Value::String("main".to_string())),
                ("Snapshot".to_string(), Value::Byte(0)),
            ])),
        );
        // Only the packs 1.20.1 ships, so it doesn't ask about missing ones.
        data.insert(
            "DataPacks".to_string(),
            Value::Compound(HashMap::from([
                (
                    "Enabled".to_string(),
                    Value::List(vec![Value::String("vanilla".to_string())]),
                ),
                ("Disabled".to_string(), Value::List(vec![])),
            ])),
        );
        if let Some(Value::Compound(player)) = data.get_mut("Player") {
            player.insert("DataVersion".to_string(), Value::Int(DATA_VERSION));
            for key in ["Inventory", "EnderItems"] {
                if let Some(Value::List(items)) = player.get_mut(key) {
                    items.retain_mut(|i| match i {
                        Value::Compound(m) => downgrade_item(m),
                        _ => false,
                    });
                }
            }
        }
    })?;
    // The maps arnis drew, and the counter of their ids.
    if let Ok(entries) = std::fs::read_dir(world.join("data")) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("dat") {
                crate::world_utils::edit_gzip_nbt(&path, |root| {
                    root.insert("DataVersion".to_string(), Value::Int(DATA_VERSION));
                })?;
            }
        }
    }
    // Template chunks from a newer game, where the area didn't reach: 1.20.1 makes its own.
    crate::world_utils::remove_untouched_template_region(world);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(name: &str, props: &[(&str, &str)]) -> HashMap<String, Value> {
        let mut m = HashMap::from([("Name".to_string(), Value::String(name.to_string()))]);
        if !props.is_empty() {
            m.insert(
                "Properties".to_string(),
                Value::Compound(
                    props
                        .iter()
                        .map(|(k, v)| (k.to_string(), Value::String(v.to_string())))
                        .collect(),
                ),
            );
        }
        m
    }

    fn name_of(m: &HashMap<String, Value>) -> &str {
        match m.get("Name") {
            Some(Value::String(s)) => s,
            _ => "",
        }
    }

    #[test]
    fn blocks_come_back_to_ones_1_20_1_knows() {
        for (new, old) in [
            ("short_grass", "grass"),
            ("iron_chain", "chain"),
            ("pale_oak_trapdoor", "birch_trapdoor"),
            ("pale_oak_log", "birch_log"),
            ("waxed_exposed_chiseled_copper", "waxed_exposed_cut_copper"),
            ("tuff_bricks", "stone_bricks"),
            ("tuff_stairs", "andesite_stairs"),
            ("waxed_oxidized_copper_bulb", "redstone_lamp"),
            ("stone_bricks", "stone_bricks"),
        ] {
            assert_eq!(block_name(new), old, "{new}");
            assert!(known(old), "{old}");
        }
    }

    #[test]
    fn unknown_properties_are_dropped_and_known_ones_kept() {
        // creaking_heart has creaking_heart_state; the birch log only keeps its axis.
        let mut s = state(
            "minecraft:creaking_heart",
            &[("axis", "x"), ("creaking_heart_state", "awake")],
        );
        downgrade_block_state(&mut s);
        assert_eq!(name_of(&s), "minecraft:birch_log");
        let Some(Value::Compound(p)) = s.get("Properties") else {
            panic!("props")
        };
        assert_eq!(p.len(), 1);
        assert_eq!(p.get("axis"), Some(&Value::String("x".into())));
    }

    #[test]
    fn a_palette_that_merges_is_repacked() {
        // Two entries that both become minecraft:grass, the second used in every other cell.
        let palette = vec![
            Value::Compound(state("minecraft:air", &[])),
            Value::Compound(state("minecraft:short_grass", &[])),
            Value::Compound(state("minecraft:grass", &[])),
        ];
        let indices: Vec<usize> = (0..4096)
            .map(|i| if i % 2 == 0 { 0 } else { 1 + i % 4 / 2 })
            .collect();
        let mut container = HashMap::from([
            ("palette".to_string(), Value::List(palette)),
            (
                "data".to_string(),
                Value::LongArray(LongArray::new(pack(&indices, 4))),
            ),
        ]);
        if let Some(Value::List(p)) = container.get_mut("palette") {
            for e in p.iter_mut() {
                if let Value::Compound(e) = e {
                    downgrade_block_state(e);
                }
            }
        }
        dedup_palette(&mut container, 4096, block_bits);
        let Some(Value::List(p)) = container.get("palette") else {
            panic!()
        };
        assert_eq!(p.len(), 2);
        let Some(Value::LongArray(d)) = container.get("data") else {
            panic!()
        };
        let back = unpack(d, 4, 4096);
        for (i, v) in back.iter().enumerate() {
            assert_eq!(*v, usize::from(i % 2 == 1), "cell {i}");
        }
    }

    #[test]
    fn map_items_go_back_to_count_and_tag() {
        let mut item = HashMap::from([
            (
                "id".to_string(),
                Value::String("minecraft:filled_map".to_string()),
            ),
            ("count".to_string(), Value::Int(1)),
            (
                "components".to_string(),
                Value::Compound(HashMap::from([(
                    "minecraft:map_id".to_string(),
                    Value::Int(7),
                )])),
            ),
        ]);
        assert!(downgrade_item(&mut item));
        assert_eq!(item.get("Count"), Some(&Value::Byte(1)));
        assert!(!item.contains_key("count") && !item.contains_key("components"));
        let Some(Value::Compound(tag)) = item.get("tag") else {
            panic!()
        };
        assert_eq!(tag.get("map"), Some(&Value::Int(7)));
    }

    #[test]
    fn modelled_item_displays_are_dropped() {
        let mut display = HashMap::from([
            (
                "id".to_string(),
                Value::String("minecraft:item_display".to_string()),
            ),
            (
                "item".to_string(),
                Value::Compound(HashMap::from([
                    (
                        "id".to_string(),
                        Value::String("minecraft:paper".to_string()),
                    ),
                    ("count".to_string(), Value::Int(1)),
                    (
                        "components".to_string(),
                        Value::Compound(HashMap::from([(
                            "minecraft:item_model".to_string(),
                            Value::String("arnis:car".to_string()),
                        )])),
                    ),
                ])),
            ),
        ]);
        assert!(!downgrade_entity(&mut display));
    }

    #[test]
    fn banners_get_pattern_codes() {
        let mut be = HashMap::from([
            (
                "id".to_string(),
                Value::String("minecraft:banner".to_string()),
            ),
            (
                "patterns".to_string(),
                Value::List(vec![Value::Compound(HashMap::from([
                    ("color".to_string(), Value::String("red".to_string())),
                    (
                        "pattern".to_string(),
                        Value::String("minecraft:stripe_top".to_string()),
                    ),
                ]))]),
            ),
        ]);
        assert!(downgrade_block_entity(&mut be));
        let Some(Value::List(p)) = be.get("Patterns") else {
            panic!()
        };
        let Value::Compound(p) = &p[0] else { panic!() };
        assert_eq!(p.get("Pattern"), Some(&Value::String("ts".into())));
        assert_eq!(p.get("Color"), Some(&Value::Int(14)));
    }
}

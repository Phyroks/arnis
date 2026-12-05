"""Builds the datapack `railgen_terrain` for a new world: Minecraft's own "large biomes" terrain,
with mountains taller and the world higher to make room for them; plains, valleys and coasts as
they were, so that railway lines find their way through. A realistic landscape at a larger scale
than vanilla, without the extreme heights of JJThunder To The Max.

The pack is built from the vanilla files in a Minecraft jar (1.20.1 or 1.21.1, the pack takes that
version's data format), so it holds no copy of them here:

    python3 make_datapack.py <minecraft jar> <out folder>

Put the folder that comes out into a new world's `datapacks` before it is first opened, and create
the world with the world type "Large Biomes" (server: level-type=minecraft:large_biomes).
"""
import json
import sys
import zipfile
from pathlib import Path

# The world's top, and where terrain is faded out below it.
MIN_Y = -64
HEIGHT = 768
TOP_SLIDE = (624, 640)
# Terrain height comes from `offset`: +1 is 128 blocks. Above the offset of about y 100 it is
# stretched by this factor: vanilla's highest peaks near y 250 rise to about 550, its hills
# near y 130 to about 190.
STRETCH_FROM = (100 - MIN_Y) / 128.0 - 1.5
STRETCH = 3.0
# How much of the stretch the land gets by its erosion: all of it where it is little eroded (the
# mountain ranges), none from moderate erosion on (hills, plains).
MOUNTAIN_EROSION = [(-1.0, 1.0), (-0.45, 1.0), (-0.2, 0.0), (1.0, 0.0)]

VANILLA = "data/minecraft/"


def main(jar: str, out: str) -> None:
    root = Path(out)
    with zipfile.ZipFile(jar) as z:
        # The data format of the jar's version: a pack of another one is refused or misread.
        pack_format = json.loads(z.read("version.json"))["pack_version"]
        pack_format = pack_format["data"] if isinstance(pack_format, dict) else pack_format

        def read(path: str):
            return json.loads(z.read(VANILLA + path))

        def write(path: str, value) -> None:
            target = root / VANILLA / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(json.dumps(value, indent=2))

        dimension = read("dimension_type/overworld.json")
        dimension["height"] = dimension["logical_height"] = HEIGHT
        dimension["min_y"] = MIN_Y
        write("dimension_type/overworld.json", dimension)

        settings = read("worldgen/noise_settings/large_biomes.json")
        settings["noise"]["height"] = HEIGHT
        settings["noise"]["min_y"] = MIN_Y
        slides = move_top_slide(settings)
        if slides != 2:
            sys.exit(f"expected the top slide in two places of the noise router, found {slides}")
        write("worldgen/noise_settings/large_biomes.json", settings)

        depth = read("worldgen/density_function/overworld_large_biomes/depth.json")
        offset = depth["argument2"]
        if offset != "minecraft:overworld_large_biomes/offset":
            sys.exit(f"depth no longer adds the offset as expected: {offset}")
        # Only where the land is little eroded, where Minecraft raises its mountain ranges: a hill
        # on a plain stretched as much would stand up as a needle.
        mountains = {
            "type": "minecraft:spline",
            "spline": {
                "coordinate": "minecraft:overworld_large_biomes/erosion",
                "points": [
                    {"location": location, "value": value, "derivative": 0.0}
                    for location, value in MOUNTAIN_EROSION
                ],
            },
        }
        depth["argument2"] = {
            "type": "minecraft:add",
            "argument1": offset,
            "argument2": {
                "type": "minecraft:mul",
                "argument1": {"type": "minecraft:mul", "argument1": STRETCH - 1.0, "argument2": mountains},
                "argument2": {
                    "type": "minecraft:max",
                    "argument1": {"type": "minecraft:add", "argument1": offset, "argument2": -STRETCH_FROM},
                    "argument2": 0.0,
                },
            },
        }
        write("worldgen/density_function/overworld_large_biomes/depth.json", depth)

    (root / "pack.mcmeta").write_text(json.dumps({
        "pack": {
            "pack_format": pack_format,
            "description": "railgen terrain: large biomes with taller mountains",
        }
    }, indent=2))


def move_top_slide(node) -> int:
    """Moves the gradient that fades terrain out at the top up to the new top; returns how often."""
    moved = 0
    if isinstance(node, dict):
        if node.get("type") == "minecraft:y_clamped_gradient" and (node.get("from_y"), node.get("to_y")) == (240, 256):
            node["from_y"], node["to_y"] = TOP_SLIDE
            moved += 1
        for value in node.values():
            moved += move_top_slide(value)
    elif isinstance(node, list):
        for value in node:
            moved += move_top_slide(value)
    return moved


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(sys.argv[1], sys.argv[2])

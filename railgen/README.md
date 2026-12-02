# railgen

Plans a railway network for a freshly generated Minecraft world and writes what the mod
Create Optimized Rails needs to build it: stations, double-track lines, bridges, tunnels,
signals. It shares only the `create_rails.json` format with arnis, none of its code.

## Use

1. In the game, in a new world: `/cor survey` writes `rail_survey.json` into the world folder.
2. `cargo run --release -- <world folder> [--stations N] [--spacing BLOCKS]` writes
   `rail_works.json` and `create_rails.json` beside it and lists what it planned.
3. In the game: `/cor works`, then `/cor import arnis`. Not `/cor import twoway`: the two
   tracks of a line each run one way.

`cargo run --release -- --demo <folder>` plans on made-up hills, without a game.

## Terrain

`terrain/make_datapack.py <minecraft 1.20.1 jar> <out folder>` builds the datapack
`railgen_terrain`: Minecraft's "large biomes" terrain with mountains three times as tall above
y 100 and the world up to y 704, plains and valleys as they were. Put it into a new world's
`datapacks` before the world is first opened, with the world type "Large Biomes". The pack is
built from the jar's own files, so none of them are kept here.

## What is where

- `survey.rs`: the terrain as the game's generator reports it.
- `plan.rs`: station sites, the line through them, the summary.
- `route.rs`: a line's course over the terrain, with its curve radius kept.
- `line.rs`: straights and arcs, the height profile, where it bridges and tunnels.
- `station.rs`: through station and terminus, in their own frame along a grid axis.
- `works.rs`: embankments, cuttings, bridges, tunnels, as operations on single columns.
- `net.rs`: tracks, signals and stops as `create_rails.json`.

The plan and what is open: `docs/plans/railgen.md` in create-optimized-rails.

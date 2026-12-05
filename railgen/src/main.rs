//! railgen: plans a railway network on terrain surveyed in the game and writes what Create
//! Optimized Rails needs to build it.
//!
//! In the game: `/cor survey` writes `rail_survey.json` into the world folder. Then
//! `railgen <world folder>` writes `rail_works.json` (earthworks, bridges, tunnels, platforms)
//! and `create_rails.json` (tracks, signals, stops) beside it, and `/cor works` followed by
//! `/cor import arnis` build them.

mod catenary;
mod geom;
mod line;
mod net;
mod plan;
mod preview;
mod route;
mod station;
mod survey;
mod works;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: railgen <world folder> [options]
       railgen --demo <folder> [options]
       railgen --catenary <world folder>

options: --stations N --branches N --spacing BLOCKS
         --fast-stations N     stations with platforms on the high-speed line (default 0)
         --platform BLOCKS     platform length at local and main line stations (default 96)
         --fast-platform BLOCKS  at the high-speed line's stations (default 192)

Reads rail_survey.json from the world folder (written by /cor survey) and writes
rail_works.json and create_rails.json into it. --demo plans on made-up hills instead
and writes their survey too. --catenary only plans the overhead line, for the network in
create_rails.json there.";

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let mut dir = None;
    let mut demo = false;
    let mut wires_only = false;
    let mut options = plan::Options { stations: 3, spacing: 900.0, branches: 0, fast_stations: 0 };
    let mut lengths = station::Lengths::default();
    while let Some(arg) = args.next() {
        let mut number = |what: &str| -> Result<f64, String> {
            args.next().and_then(|v| v.parse().ok()).filter(|v| *v > 0.0).ok_or(format!("{what} needs a number\n\n{USAGE}"))
        };
        match arg.as_str() {
            "--demo" => demo = true,
            "--catenary" => wires_only = true,
            "--stations" => options.stations = number("--stations")? as usize,
            "--spacing" => options.spacing = number("--spacing")?,
            "--branches" => options.branches = number("--branches")? as usize,
            "--fast-stations" => options.fast_stations = number("--fast-stations")? as usize,
            // Shorter platforms than the stations' throats were drawn for would leave them out of shape.
            "--platform" => lengths.platform = number("--platform")?.clamp(48.0, 512.0),
            "--fast-platform" => lengths.fast_platform = number("--fast-platform")?.clamp(96.0, 768.0),
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            _ if dir.is_none() && !arg.starts_with('-') => dir = Some(PathBuf::from(arg)),
            _ => return Err(format!("unknown argument {arg}\n\n{USAGE}")),
        }
    }
    let dir = dir.ok_or(USAGE)?;
    station::set_lengths(lengths);
    if wires_only {
        let net = net::Net::load(&dir)?;
        // Without the works' plan: the masts know nothing of platforms and bridges.
        let wires = catenary::plan(&net, &Default::default());
        wires.write(&dir).map_err(|e| format!("{}: {e}", catenary::FILE_NAME))?;
        println!("overhead line: {} masts for {} tracks, written to {}", wires.masts(), net.tracks.len(), dir.display());
        return Ok(());
    }
    if options.stations < 2 {
        return Err("a network needs at least 2 stations".into());
    }
    let survey = if demo {
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let s = survey::Survey::synthetic(4096, 8);
        s.save(&dir.join(survey::FILE_NAME)).map_err(|e| e.to_string())?;
        s
    } else {
        survey::Survey::load(&dir.join(survey::FILE_NAME))?
    };
    let (net, works, summary) = plan::plan(&survey, &options)?;
    works.write(&dir).map_err(|e| format!("{}: {e}", works::FILE_NAME))?;
    net.write(&dir).map_err(|e| format!("{}: {e}", net::FILE_NAME))?;
    let wires = catenary::plan(&net, works.columns());
    wires.write(&dir).map_err(|e| format!("{}: {e}", catenary::FILE_NAME))?;
    preview::write(&dir, &survey, &net, &summary).map_err(|e| format!("{}: {e}", preview::FILE_NAME))?;
    println!("overhead line: {} masts, {} tensioning devices", wires.masts(), wires.tensioners());

    println!("{} stations:", summary.stations.len());
    for (name, x, y, z) in &summary.stations {
        println!("  {name} at {x} {y} {z}");
    }
    for (name, len, bridges, tunnels) in &summary.lines {
        println!(
            "{name}: {len} blocks, {} bridge(s) of {} blocks, {} tunnel(s) of {} blocks",
            bridges.1, bridges.0, tunnels.1, tunnels.0
        );
    }
    for note in &summary.notes {
        println!("note: {note}");
    }
    for (bridge, len, (x, y, z), [from, to]) in &summary.structures {
        let kind = if *bridge { "bridge" } else { "tunnel" };
        println!("  {kind} of {len} blocks at {x} {y} {z}, from {} {} to {} {}", from.0, from.1, to.0, to.1);
    }
    println!(
        "{} tracks, {} signals and stops, {} building steps written to {}",
        net.tracks.len(),
        net.features.len(),
        works.len(),
        dir.display()
    );
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

//! railworld: generates Minecraft worlds with a railway network on demand. Each job gets its own NeoForge
//! 1.21.1 server with Create, Create Optimized Rails, Create Managed Railways and Pantographs & Wires, a world of
//! large biomes with taller mountains, a survey of it, a network planned by railgen, and the build of that network:
//! earthworks, tracks, signals, overhead line. What comes out is the world as a zip and the mods to play it with.

mod datapack;
mod job;
mod pack;
mod server;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: railworld run --root DIR --mods DIR --railgen PATH [--java PATH] [options]
       railworld status --root DIR [JOB]

run generates a world and waits until it is done; its job folder is ROOT/jobs/<id>, its status job.json there.
  --mods DIR       the mod jars for NeoForge 1.21.1 the server loads and the world is played with
  --railgen PATH   the railgen program that plans the network
  --java PATH      Java 21 (default: java)
options:
  --name NAME      the world's name (default: the job id)
  --seed N         the world's seed (default: random)
  --size BLOCKS    half the side of the square the network lies in (default 8192)
  --survey-step N  distance between surveyed points (default 16)
  --stations N     stations of the main network (default 20)
  --spacing BLOCKS least distance between stations (default 1400)
  --branches N     branch lines beyond the main network (default 8)
  --memory GB      the server's memory (default 16)
status lists the jobs under ROOT, or shows one.";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let command = args.next().ok_or(USAGE)?;
    let mut opts: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut rest = Vec::new();
    while let Some(arg) = args.next() {
        if let Some(key) = arg.strip_prefix("--") {
            let value = args.next().ok_or(format!("--{key} needs a value\n\n{USAGE}"))?;
            opts.insert(key.to_string(), value);
        } else {
            rest.push(arg);
        }
    }
    let root = PathBuf::from(opts.remove("root").ok_or(format!("--root is missing\n\n{USAGE}"))?);
    match command.as_str() {
        "run" => {
            let env = job::Env {
                root: root.clone(),
                java: opts.remove("java").unwrap_or_else(|| "java".into()),
                mods: PathBuf::from(opts.remove("mods").ok_or(format!("--mods is missing\n\n{USAGE}"))?),
                railgen: PathBuf::from(opts.remove("railgen").ok_or(format!("--railgen is missing\n\n{USAGE}"))?),
            };
            let mut number = |key: &str, default: i64| -> Result<i64, String> {
                opts.remove(key).map_or(Ok(default), |v| v.parse().map_err(|_| format!("--{key} needs a number")))
            };
            let id = format!("{}", job::now());
            let seed = number("seed", random_seed())?;
            let params = job::Params {
                name: String::new(),
                seed,
                size: number("size", 8192)? as u32,
                survey_step: number("survey-step", 16)? as u32,
                stations: number("stations", 20)? as u32,
                spacing: number("spacing", 1400)? as u32,
                branches: number("branches", 8)? as u32,
                memory_gb: number("memory", 16)? as u32,
            };
            let params = job::Params { name: opts.remove("name").unwrap_or_else(|| format!("railworld-{id}")), ..params };
            if let Some(key) = opts.keys().next() {
                return Err(format!("unknown option --{key}\n\n{USAGE}"));
            }
            let dir = root.join("jobs").join(&id);
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            let status = job::Status::new(id.clone(), params);
            std::fs::write(dir.join("job.json"), serde_json::to_string_pretty(&status).unwrap()).map_err(|e| e.to_string())?;
            println!("job {id} in {}", dir.display());
            job::run(&dir, &env)?;
            let done = job::Status::load(&dir)?;
            for step in &done.steps {
                println!("{:9} {}", step.name, step.detail.as_deref().unwrap_or(""));
            }
            Ok(())
        }
        "status" => {
            let jobs = root.join("jobs");
            let ids: Vec<String> = match rest.first() {
                Some(id) => vec![id.clone()],
                None => {
                    let mut ids: Vec<String> = std::fs::read_dir(&jobs)
                        .map_err(|e| format!("{}: {e}", jobs.display()))?
                        .flatten()
                        .map(|e| e.file_name().to_string_lossy().to_string())
                        .collect();
                    ids.sort();
                    ids
                }
            };
            for id in ids {
                let s = job::Status::load(&jobs.join(&id))?;
                let current = s.steps.iter().find(|st| st.state == job::State::Running || st.state == job::State::Failed);
                let at = current.map_or(String::new(), |st| format!(" at {} {}%", st.name, st.progress.unwrap_or(0)));
                println!("{id} {:?}{at} {}", s.state, s.error.as_deref().unwrap_or(""));
            }
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

/// A seed from the clock: different for every job, as Minecraft's own would be.
fn random_seed() -> i64 {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    (nanos as i64).wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407)
}

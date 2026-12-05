//! railworld: generates Minecraft worlds with a railway network on demand. Each job gets its own NeoForge
//! 1.21.1 server with Create, Create Optimized Rails, Create Managed Railways and Pantographs & Wires, a world of
//! large biomes with taller mountains, a survey of it, a network planned by railgen, and the build of that network:
//! earthworks, tracks, signals, overhead line. What comes out is the world as a zip and the mods to play it with.

mod datapack;
mod job;
mod mods;
mod pack;
mod server;
mod service;
mod strips;

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: railworld run   --root DIR [--mods DIR] --railgen PATH [--java PATH] [world options]
       railworld serve --root DIR [--mods DIR] --railgen PATH [--java PATH] [--listen ADDR] [--parallel N] [--token T]
       railworld status --root DIR [JOB]

run generates one world and waits until it is done; serve takes jobs over HTTP (see service.rs) and runs
--parallel of them at a time (default 1) on --listen (default 127.0.0.1:7878); with --token (or RAILWORLD_TOKEN)
every request needs it; with --exit-with-stdin yes it cancels its jobs and ends when its input closes (as when the
app that started it ends). Jobs live in ROOT/jobs/<id>, their status in job.json there.
  --mods DIR       the mod jars for NeoForge 1.21.1 the server loads and the world is played with (default
                   ROOT/mods, which the app fills over HTTP)
  --railgen PATH   the railgen program that plans the network
  --java PATH      Java 21 (default: java)
world options:
  --name NAME      the world's name (default: from the job id)
  --seed N         the world's seed (default: random)
  --size BLOCKS    half the side of the square the network lies in (default 8192)
  --survey-step N  distance between surveyed points (default 16)
  --stations N     stations of the main network (default 20)
  --spacing BLOCKS least distance between stations (default 1400)
  --branches N     branch lines beyond the main network (default 8)
  --memory GB      the server's memory (default: 60 % of this machine's, shared by the jobs at a time)
  --fast-stations N    stations with platforms on the high-speed line (default 0)
  --platform BLOCKS    platform length at local and main line stations (default 96)
  --fast-platform BLOCKS  at the high-speed line's stations (default 192)";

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
    let mut opts: HashMap<String, String> = HashMap::new();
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
            let env = env(&root, &mut opts)?;
            // The same parameters as over HTTP, under their JSON names.
            let mut params = serde_json::Map::new();
            for (flag, key) in [
                ("name", "name"),
                ("seed", "seed"),
                ("size", "size"),
                ("survey-step", "survey_step"),
                ("stations", "stations"),
                ("spacing", "spacing"),
                ("branches", "branches"),
                ("memory", "memory_gb"),
                ("fast-stations", "fast_stations"),
                ("platform", "platform"),
                ("fast-platform", "fast_platform"),
            ] {
                if let Some(v) = opts.remove(flag) {
                    params.insert(key.into(), serde_json::Value::String(v));
                }
            }
            unknown(&opts)?;
            // Nobody to approve a plan on the command line: it builds straight on.
            params.insert("review".into(), serde_json::Value::Bool(false));
            let (id, dir) = job::create(&root, &serde_json::Value::Object(params))?;
            println!("job {id} in {}", dir.display());
            let result = job::run(&dir, &env);
            let done = job::Status::load(&dir)?;
            for step in &done.steps {
                println!("{:9} {}", step.name, step.detail.as_deref().unwrap_or(""));
            }
            result
        }
        "serve" => {
            let mut env = env(&root, &mut opts)?;
            let listen = opts.remove("listen").unwrap_or_else(|| "127.0.0.1:7878".into());
            let parallel = opts.remove("parallel").map_or(Ok(1), |v| v.parse().map_err(|_| "--parallel needs a number".to_string()))?;
            env.parallel = parallel;
            let token = opts.remove("token").or_else(|| std::env::var("RAILWORLD_TOKEN").ok()).filter(|t| !t.is_empty());
            let exit_with_stdin = opts.remove("exit-with-stdin").is_some_and(|v| v == "yes");
            unknown(&opts)?;
            if token.is_none() && !listen.starts_with("127.0.0.1") && !listen.starts_with("localhost") {
                return Err("serving beyond this machine needs a --token".into());
            }
            service::serve(env, &listen, parallel, token, exit_with_stdin)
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

fn env(root: &std::path::Path, opts: &mut HashMap<String, String>) -> Result<job::Env, String> {
    Ok(job::Env {
        root: root.to_path_buf(),
        java: opts.remove("java").unwrap_or_else(|| "java".into()),
        // Without one, ROOT/mods: on a server the app sends its mods there.
        mods: opts.remove("mods").map_or_else(|| root.join("mods"), PathBuf::from),
        railgen: PathBuf::from(opts.remove("railgen").ok_or(format!("--railgen is missing\n\n{USAGE}"))?),
        parallel: 1,
    })
}

fn unknown(opts: &HashMap<String, String>) -> Result<(), String> {
    match opts.keys().next() {
        Some(key) => Err(format!("unknown option --{key}\n\n{USAGE}")),
        None => Ok(()),
    }
}

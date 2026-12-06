//! What a finished job hands out: the world as a zip for a game's saves, a Modrinth pack (mods and world, to import
//! into a launcher) and a ready NeoForge server (libraries, start scripts, mods, configs, world).

use crate::job::Params;
use serde_json::json;
use sha1::Digest;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Files of a world that only matter while a server runs it.
const SKIP: [&str; 1] = ["session.lock"];

/// A zip being written: folders and files go in under names of its own.
struct Zip {
    zip: zip::ZipWriter<std::fs::File>,
    options: zip::write::SimpleFileOptions,
}

impl Zip {
    fn create(out: &Path) -> Result<Zip, String> {
        let file = std::fs::File::create(out).map_err(|e| format!("{}: {e}", out.display()))?;
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .large_file(true)
            .unix_permissions(0o644);
        Ok(Zip { zip: zip::ZipWriter::new(file), options })
    }

    fn bytes(&mut self, name: &str, bytes: &[u8], executable: bool) -> Result<(), String> {
        let options = if executable { self.options.unix_permissions(0o755) } else { self.options };
        self.zip.start_file(name, options).map_err(|e| e.to_string())?;
        self.zip.write_all(bytes).map_err(|e| e.to_string())
    }

    /// The folder `dir` (links followed) under `prefix`.
    fn dir(&mut self, dir: &Path, prefix: &str) -> Result<(), String> {
        let mut stack = vec![dir.to_path_buf()];
        while let Some(at) = stack.pop() {
            let mut entries: Vec<_> = std::fs::read_dir(&at).map_err(|e| format!("{}: {e}", at.display()))?.flatten().collect();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                let path = entry.path();
                let rel = path.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/");
                if SKIP.contains(&rel.as_str()) {
                    continue;
                }
                if path.is_dir() {
                    // A folder needs to be enterable: rwxr-xr-x.
                    self.zip.add_directory(format!("{prefix}{rel}/"), self.options.unix_permissions(0o755)).map_err(|e| e.to_string())?;
                    stack.push(path);
                } else {
                    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                    self.bytes(&format!("{prefix}{rel}"), &bytes, false)?;
                }
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<(), String> {
        self.zip.finish().map(|_| ()).map_err(|e| e.to_string())
    }
}

/// Writes to a file beside `out` and moves it there when done: a half written pack is never handed out.
fn write_whole(out: &Path, build: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    let part = out.with_extension("part");
    match build(&part) {
        Ok(()) => std::fs::rename(&part, out).map_err(|e| e.to_string()),
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

pub fn zip_world(world: &Path, name: &str, out: &Path) -> Result<(), String> {
    let mut zip = Zip::create(out)?;
    zip.dir(world, &format!("{name}/"))?;
    zip.finish()
}

/// The mod jars of a job's server, by name.
fn jars(mods: &Path) -> Result<Vec<PathBuf>, String> {
    let mut jars: Vec<PathBuf> = std::fs::read_dir(mods)
        .map_err(|e| format!("{}: {e}", mods.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "jar"))
        .collect();
    jars.sort();
    Ok(jars)
}

/// Where Modrinth has each of these jars (by SHA-1): its download address; jars it does not have are left out.
fn on_modrinth(sha1s: &[String]) -> std::collections::HashMap<String, String> {
    let mut found = std::collections::HashMap::new();
    let response = ureq::post("https://api.modrinth.com/v2/version_files")
        .set("User-Agent", "railworld (github.com/Phyroks/railworld)")
        .timeout(std::time::Duration::from_secs(30))
        .send_json(json!({"hashes": sha1s, "algorithm": "sha1"}));
    // Without Modrinth every jar goes into the pack itself.
    let Ok(response) = response else { return found };
    let Ok(versions) = response.into_json::<serde_json::Value>() else { return found };
    for sha1 in sha1s {
        let files = versions.get(sha1).and_then(|v| v["files"].as_array()).cloned().unwrap_or_default();
        if let Some(url) = files.iter().find(|f| f["hashes"]["sha1"] == sha1.as_str()).and_then(|f| f["url"].as_str()) {
            found.insert(sha1.clone(), url.to_string());
        }
    }
    found
}

/// Which of these jars (by SHA-1) Modrinth knows as client mods that do not run on a server, such as a renderer or
/// shaders: a dedicated server stops on their first look at the graphics library. Nothing without Modrinth.
pub fn client_only(sha1s: &[String]) -> std::collections::HashSet<String> {
    let mut found = std::collections::HashSet::new();
    let get = |request: ureq::Request| request.set("User-Agent", "railworld (github.com/Phyroks/railworld)").timeout(std::time::Duration::from_secs(30));
    let Ok(response) = get(ureq::post("https://api.modrinth.com/v2/version_files")).send_json(json!({"hashes": sha1s, "algorithm": "sha1"})) else {
        return found;
    };
    let Ok(versions) = response.into_json::<serde_json::Value>() else { return found };
    let project_of: Vec<(String, String)> = sha1s
        .iter()
        .filter_map(|sha1| Some((sha1.clone(), versions.get(sha1)?["project_id"].as_str()?.to_string())))
        .collect();
    if project_of.is_empty() {
        return found;
    }
    let ids = serde_json::to_string(&project_of.iter().map(|p| &p.1).collect::<Vec<_>>()).unwrap();
    let Ok(response) = get(ureq::get("https://api.modrinth.com/v2/projects")).query("ids", &ids).call() else { return found };
    let Ok(projects) = response.into_json::<Vec<serde_json::Value>>() else { return found };
    for (sha1, project) in project_of {
        if projects.iter().any(|p| p["id"] == project.as_str() && p["server_side"] == "unsupported") {
            found.insert(sha1);
        }
    }
    found
}

/// A Modrinth pack (.mrpack) of the job's mods and world: Minecraft 1.21.1 with NeoForge, the mods Modrinth has by
/// their download, the others and the world (under saves/) in the pack's overrides; without `world` the mods alone,
/// for players joining a server that has it.
pub fn modpack(job: &Path, params: &Params, id: &str, out: &Path, world: bool) -> Result<(), String> {
    let server = job.join("server");
    let jars = jars(&server.join("mods"))?;
    let mut sums: Vec<(PathBuf, Vec<u8>, String, String)> = Vec::new();
    for jar in &jars {
        let bytes = std::fs::read(jar).map_err(|e| format!("{}: {e}", jar.display()))?;
        let sha1 = format!("{:x}", sha1::Sha1::digest(&bytes));
        let sha512 = format!("{:x}", sha2::Sha512::digest(&bytes));
        sums.push((jar.clone(), bytes, sha1, sha512));
    }
    let hosted = on_modrinth(&sums.iter().map(|s| s.2.clone()).collect::<Vec<_>>());
    write_whole(out, |part| {
        let mut zip = Zip::create(part)?;
        let mut files = Vec::new();
        for (jar, bytes, sha1, sha512) in &sums {
            let name = jar.file_name().unwrap().to_string_lossy().to_string();
            match hosted.get(sha1) {
                Some(url) => files.push(json!({
                    "path": format!("mods/{name}"),
                    "hashes": {"sha1": sha1, "sha512": sha512},
                    "env": {"client": "required", "server": "required"},
                    "downloads": [url],
                    "fileSize": bytes.len(),
                })),
                None => zip.bytes(&format!("overrides/mods/{name}"), bytes, false)?,
            }
        }
        let index = json!({
            "formatVersion": 1,
            "game": "minecraft",
            "versionId": id,
            "name": if world { params.name.clone() } else { format!("{} (Mods)", params.name) },
            "summary": if world {
                format!("Railworld: {} Bahnhöfe, Seed {}. Die Welt liegt unter saves/{}.", params.stations, params.seed, params.name)
            } else {
                format!("Railworld: die Mods für „{}“, ohne die Welt, zum Spielen auf einem Server mit ihr.", params.name)
            },
            "files": files,
            "dependencies": {"minecraft": "1.21.1", "neoforge": crate::server::NEOFORGE},
        });
        zip.bytes("modrinth.index.json", serde_json::to_string_pretty(&index).unwrap().as_bytes(), false)?;
        if world {
            zip.dir(&server.join("world"), &format!("overrides/saves/{}/", params.name))?;
        }
        zip.finish()
    })
}

/// A NeoForge server for the world, ready to start once its EULA is accepted: libraries, start scripts, mods,
/// configs and the world, all under one folder.
pub fn server_zip(job: &Path, params: &Params, out: &Path) -> Result<(), String> {
    let server = job.join("server");
    // Everything at the top, as a server panel unpacks it into a server's folder (Pelican, Pterodactyl): their
    // NeoForge start runs `java @unix_args.txt` right there, not run.sh. Unpacked by hand, a folder of its own.
    let root = String::new();
    write_whole(out, |part| {
        let mut zip = Zip::create(part)?;
        zip.dir(&server.join("libraries"), &format!("{root}libraries/"))?;
        // The start arguments NeoForge keeps among its libraries, beside run.sh too, for a panel's java @unix_args.txt.
        let args = server.join("libraries/net/neoforged/neoforge").join(crate::server::NEOFORGE);
        for file in ["unix_args.txt", "win_args.txt"] {
            if let Ok(bytes) = std::fs::read(args.join(file)) {
                zip.bytes(&format!("{root}{file}"), &bytes, false)?;
            }
        }
        for script in ["run.sh", "run.bat"] {
            if let Ok(bytes) = std::fs::read(server.join(script)) {
                zip.bytes(&format!("{root}{script}"), &bytes, script == "run.sh")?;
            }
        }
        zip.dir(&server.join("mods"), &format!("{root}mods/"))?;
        for folder in ["config", "defaultconfigs"] {
            if server.join(folder).is_dir() {
                zip.dir(&server.join(folder), &format!("{root}{folder}/"))?;
            }
        }
        zip.dir(&server.join("world"), &format!("{root}world/"))?;
        // A server for players: their accounts checked, no remote console, the usual port.
        let properties = format!(
            "level-name=world\nlevel-seed={}\nlevel-type=minecraft\\:large_biomes\nserver-port=25565\nonline-mode=true\n\
             enable-rcon=false\nmotd=Railworld: {}\nview-distance=10\nsimulation-distance=8\nspawn-protection=0\n",
            params.seed, params.name
        );
        zip.bytes(&format!("{root}server.properties"), properties.as_bytes(), false)?;
        zip.bytes(&format!("{root}user_jvm_args.txt"), format!("-Xmx{}G\n", params.memory_gb.max(6)).as_bytes(), false)?;
        zip.bytes(&format!("{root}eula.txt"), b"# https://aka.ms/MinecraftEULA - set to true to accept it\neula=false\n", false)?;
        let readme = format!(
            "Railworld-Server für „{name}“ (Minecraft 1.21.1, NeoForge {neoforge})\n\n\
             1. Java 21 installieren.\n\
             2. In eula.txt eula=true setzen (Minecraft-EULA akzeptieren).\n\
             3. Starten: ./run.sh (Linux, macOS) oder run.bat (Windows).\n\
             In einem Server-Panel (Pelican, Pterodactyl) die Zip im Server-Ordner entpacken und mit dem NeoForge-Egg\n\
             starten: es ruft java @unix_args.txt auf, die Datei liegt hier oben.\n\n\
             Speicher: user_jvm_args.txt (jetzt -Xmx{memory}G). Port 25565, in server.properties.\n\
             Spieler brauchen dieselben Mods: das Modrinth-Pack aus Railworld Studio, oder den Ordner mods/ von hier.\n",
            name = params.name,
            neoforge = crate::server::NEOFORGE,
            memory = params.memory_gb.max(6)
        );
        zip.bytes(&format!("{root}LIESMICH.txt"), readme.as_bytes(), false)?;
        zip.finish()
    })
}

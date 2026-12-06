//! A NeoForge server for one job: installed once into a cache, set up per job with its own world, ports and mods,
//! started as a child process and driven over RCON, its log read for what it reports.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub const NEOFORGE: &str = "21.1.219";
/// What each server tick gives the mods' build steps, in ms (they keep to 40 on a played server).
const TICK_BUDGET_MS: u32 = 200;
const RCON_PASSWORD: &str = "railworld";
/// Log lines a failed job reports of its server.
const LAST_LINES: usize = 16;
/// Stack lines reported under each error line: enough to see which mod it came from.
const STACK_LINES: usize = 5;
/// In a job's server folder: the client mods of the mods folder that the server was not given.
const LEFT_OUT: &str = "client-mods-left-out.txt";

/// A program to run in the background: on Windows without a console window of its own, which would pop up for every
/// Java and railgen the service starts.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Lines in the log that mean the server will not get any further.
const FATAL: [&str; 4] = ["OutOfMemoryError", "Failed to initialize server", "Caught exception in thread \"Server thread\"", "Crash report saved"];

/// The NeoForge server installed in `cache`, installed there first if it is not yet.
pub fn install(cache: &Path, java: &str, log: &mut dyn FnMut(&str)) -> Result<PathBuf, String> {
    let dir = cache.join(format!("neoforge-{NEOFORGE}"));
    if dir.join("run.sh").exists() || dir.join("run.bat").exists() {
        return Ok(dir);
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let installer = dir.join("installer.jar");
    let url = format!("https://maven.neoforged.net/releases/net/neoforged/neoforge/{NEOFORGE}/neoforge-{NEOFORGE}-installer.jar");
    log(&format!("downloading NeoForge {NEOFORGE}"));
    let mut body = Vec::new();
    ureq::get(&url).call().map_err(|e| format!("{url}: {e}"))?.into_reader().read_to_end(&mut body).map_err(|e| e.to_string())?;
    std::fs::write(&installer, body).map_err(|e| e.to_string())?;
    log("installing the server");
    let status = command(java)
        .args(["-jar", "installer.jar", "--install-server", "."])
        .current_dir(&dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("{java}: {e}"))?;
    let _ = std::fs::remove_file(&installer);
    if !status.success() || !(dir.join("run.sh").exists() || dir.join("run.bat").exists()) {
        return Err(format!("the NeoForge installer failed ({status})"));
    }
    Ok(dir)
}

/// The vanilla Minecraft jar with the game's data files, inside an installed server.
pub fn vanilla_jar(server: &Path) -> Result<PathBuf, String> {
    let root = server.join("libraries/net/minecraft/server");
    for version in std::fs::read_dir(&root).map_err(|e| format!("{}: {e}", root.display()))?.flatten() {
        for file in std::fs::read_dir(version.path()).into_iter().flatten().flatten() {
            if file.file_name().to_string_lossy().ends_with("-extra.jar") {
                return Ok(file.path());
            }
        }
    }
    Err(format!("no Minecraft jar with data files under {}", root.display()))
}

/// What a job's server needs: where it runs, its world's seed, memory and the mods to load.
pub struct Setup<'a> {
    pub installed: &'a Path,
    pub dir: &'a Path,
    pub seed: i64,
    pub memory_gb: u32,
    pub mods: &'a Path,
}

pub struct Ports {
    pub game: u16,
    pub rcon: u16,
}

/// Prepares `setup.dir` to run the installed server: its libraries shared, its own settings, ports and mods.
pub fn prepare(setup: &Setup) -> Result<Ports, String> {
    let dir = setup.dir;
    std::fs::create_dir_all(dir.join("mods")).map_err(|e| format!("{}: {e}", dir.display()))?;
    let libraries = dir.join("libraries");
    if !libraries.exists() {
        link(&setup.installed.join("libraries"), &libraries)?;
    }
    for file in ["run.sh", "run.bat"] {
        if setup.installed.join(file).exists() {
            std::fs::copy(setup.installed.join(file), dir.join(file)).map_err(|e| e.to_string())?;
        }
    }
    let mut jars: Vec<(PathBuf, String)> = Vec::new();
    for entry in std::fs::read_dir(setup.mods).map_err(|e| format!("mods folder {}: {e}", setup.mods.display()))?.flatten() {
        if entry.path().extension().is_some_and(|e| e == "jar") {
            let bytes = std::fs::read(entry.path()).map_err(|e| format!("{}: {e}", entry.path().display()))?;
            jars.push((entry.path(), format!("{:x}", <sha1::Sha1 as sha1::Digest>::digest(&bytes))));
        }
    }
    if jars.is_empty() {
        return Err(format!("no mods in {}", setup.mods.display()));
    }
    // A mods folder shared with the game may hold client mods: the server would stop on them.
    let client = crate::pack::client_only(&jars.iter().map(|j| j.1.clone()).collect::<Vec<_>>());
    let mut left_out = Vec::new();
    for (path, sha1) in &jars {
        let name = path.file_name().unwrap();
        if client.contains(sha1) {
            left_out.push(name.to_string_lossy().to_string());
            let _ = std::fs::remove_file(dir.join("mods").join(name));
            continue;
        }
        std::fs::copy(path, dir.join("mods").join(name)).map_err(|e| e.to_string())?;
    }
    let _ = std::fs::write(dir.join(LEFT_OUT), left_out.join("\n"));
    let ports = Ports { game: free_port()?, rcon: free_port()? };
    let properties = format!(
        "level-seed={}\nlevel-type=minecraft\\:large_biomes\nlevel-name=world\nserver-port={}\nenable-rcon=true\nrcon.port={}\n\
         rcon.password={RCON_PASSWORD}\nonline-mode=false\nspawn-protection=0\nmax-tick-time=-1\nview-distance=6\n\
         simulation-distance=4\nspawn-monsters=false\ngenerate-structures=true\nmotd=railworld\n",
        setup.seed, ports.game, ports.rcon
    );
    std::fs::write(dir.join("server.properties"), properties).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("eula.txt"), "eula=true\n").map_err(|e| e.to_string())?;
    // Nobody plays on this server: the build steps may take most of each tick, not the 40 ms that keep a played
    // server smooth.
    let args = format!("-Xmx{}G\n-Drailworld.tickBudgetMs={TICK_BUDGET_MS}\n", setup.memory_gb);
    std::fs::write(dir.join("user_jvm_args.txt"), args).map_err(|e| e.to_string())?;
    Ok(ports)
}

#[cfg(unix)]
fn link(from: &Path, to: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(from, to).map_err(|e| format!("{}: {e}", to.display()))
}

/// Windows lets only some users make links: where it does not, the libraries are copied (a few hundred MB).
#[cfg(windows)]
fn link(from: &Path, to: &Path) -> Result<(), String> {
    if std::os::windows::fs::symlink_dir(from, to).is_ok() {
        return Ok(());
    }
    copy_dir(from, to).map_err(|e| format!("{}: {e}", to.display()))
}

#[cfg(windows)]
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn free_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    Ok(listener.local_addr().map_err(|e| e.to_string())?.port())
}

/// A running server: its process, its log, and RCON once it is up.
pub struct Server {
    child: Child,
    log: PathBuf,
    rcon: Option<Rcon>,
    rcon_port: u16,
    /// How far into the log lines were already read for markers.
    read_to: u64,
    /// A file whose appearing cancels the job: waiting ends, and dropping the server stops it.
    cancel: PathBuf,
    /// When it started: crash reports from before are not its own.
    started: std::time::SystemTime,
}

impl Server {
    pub fn start(dir: &Path, java: &str, ports: &Ports, cancel: PathBuf) -> Result<Server, String> {
        let log = dir.join("server.log");
        let out = std::fs::File::create(&log).map_err(|e| e.to_string())?;
        let err = out.try_clone().map_err(|e| e.to_string())?;
        // run.sh and run.bat only add the arguments file to java; calling java directly works the same on every
        // system, with Windows' own file (its class path is separated differently).
        let (script, suffix) = if cfg!(windows) { ("run.bat", "win_args.txt") } else { ("run.sh", "unix_args.txt") };
        let args = std::fs::read_to_string(dir.join(script)).map_err(|e| format!("{script}: {e}"))?;
        let unix_args = args
            .split_whitespace()
            .find(|a| a.starts_with("@libraries/") && a.ends_with(suffix))
            .ok_or(format!("{script} names no arguments file"))?
            .trim_end_matches('%')
            .to_string();
        let child = command(java)
            .args(["@user_jvm_args.txt", &unix_args, "nogui"])
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(out)
            .stderr(err)
            .spawn()
            .map_err(|e| format!("{java}: {e}"))?;
        Ok(Server { child, log, rcon: None, rcon_port: ports.rcon, read_to: 0, cancel, started: std::time::SystemTime::now() })
    }

    /// Waits until a log line contains `marker`, giving every new line to `line`; fails on a fatal line, when
    /// the server exits, or after `timeout`. Returns the line found.
    pub fn wait_for(&mut self, marker: &str, timeout: Duration, line: &mut dyn FnMut(&str)) -> Result<String, String> {
        let start = Instant::now();
        loop {
            let text = std::fs::read(&self.log).map_err(|e| e.to_string())?;
            let new = &text[(self.read_to as usize).min(text.len())..];
            // Only whole lines; a half written one is read again next time.
            for raw in new.split_inclusive(|&b| b == b'\n').filter(|l| l.ends_with(b"\n")) {
                self.read_to += raw.len() as u64;
                let l = String::from_utf8_lossy(raw);
                let l = l.trim_end();
                line(l);
                if FATAL.iter().any(|f| l.contains(f)) {
                    let fatal = l.trim().to_string();
                    return Err(format!("the server failed: {fatal}{}", self.why()));
                }
                if l.contains(marker) {
                    return Ok(l.to_string());
                }
            }
            if self.cancel.exists() {
                return Err("cancelled".into());
            }
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(format!("the server stopped ({status}) before \"{marker}\"{}", self.why()));
            }
            if start.elapsed() > timeout {
                return Err(format!("no \"{marker}\" from the server within {} minutes", timeout.as_secs() / 60));
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }

    /// What the log tells of why the server ended: its crash report's description, if it wrote one, and its last
    /// error lines (or, without any, its last lines). A server stopping with code 0 said nothing else of it.
    fn why(&self) -> String {
        let mut out = String::new();
        let dir = self.log.parent().unwrap_or(Path::new("."));
        let newest = std::fs::read_dir(dir.join("crash-reports"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .filter(|(at, _)| *at >= self.started)
            .max();
        if let Some((_, path)) = newest {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let mut lines = text.lines();
            let description = lines.find(|l| l.starts_with("Description:")).unwrap_or("").trim();
            // The exception follows the description after an empty line.
            let cause = lines.find(|l| !l.trim().is_empty()).unwrap_or("").trim();
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            out += &format!("\ncrash report {name}: {description} {cause}");
        }
        let text = String::from_utf8_lossy(&std::fs::read(&self.log).unwrap_or_default()).to_string();
        let lines: Vec<&str> = text.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect();
        let error = |l: &str| l.contains("/ERROR]") || l.contains("/FATAL]") || l.contains("Exception") || l.contains("Error:") || l.starts_with("Caused by");
        let stack = |l: &str| l.trim_start().starts_with("at ");
        // Each error line with the first lines of its stack under it.
        let mut picked: Vec<&str> = Vec::new();
        let mut under = usize::MAX;
        for l in &lines {
            if error(l) {
                picked.push(l);
                under = 0;
            } else if stack(l) && under < STACK_LINES {
                picked.push(l);
                under += 1;
            } else if !stack(l) {
                under = usize::MAX;
            }
        }
        if picked.is_empty() {
            picked = lines;
        }
        let left_out = std::fs::read_to_string(dir.join(LEFT_OUT)).unwrap_or_default();
        if !left_out.trim().is_empty() {
            out += &format!("\nclient mods left out of the server: {}", left_out.trim().replace('\n', ", "));
        }
        let from = picked.len().saturating_sub(LAST_LINES);
        if !picked.is_empty() {
            out += "\nlast lines of the server log:";
            for l in &picked[from..] {
                let l: String = l.chars().take(400).collect();
                out += &format!("\n  {l}");
            }
        }
        out
    }

    pub fn command(&mut self, command: &str) -> Result<String, String> {
        if self.rcon.is_none() {
            self.rcon = Some(Rcon::connect(self.rcon_port)?);
        }
        self.rcon.as_mut().unwrap().run(command)
    }

    /// Saves the world and stops the server, waiting for it to exit.
    pub fn stop(mut self, line: &mut dyn FnMut(&str)) -> Result<(), String> {
        self.command("save-all flush")?;
        self.wait_for("Saved the game", Duration::from_secs(600), line)?;
        let _ = self.command("stop");
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(300) {
            if let Ok(Some(_)) = self.child.try_wait() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        let _ = self.child.kill();
        Err("the server did not stop within 5 minutes".into())
    }
}

impl Drop for Server {
    /// A job that fails leaves no server running.
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            if let Some(stdin) = self.child.stdin.as_mut() {
                let _ = stdin.write_all(b"stop\n");
            }
            for _ in 0..60 {
                if let Ok(Some(_)) = self.child.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
            let _ = self.child.kill();
        }
    }
}

/// Minecraft's remote console.
struct Rcon {
    stream: TcpStream,
    next: i32,
}

impl Rcon {
    fn connect(port: u16) -> Result<Rcon, String> {
        let stream = TcpStream::connect(("127.0.0.1", port)).map_err(|e| format!("RCON on port {port}: {e}"))?;
        stream.set_read_timeout(Some(Duration::from_secs(900))).map_err(|e| e.to_string())?;
        let mut rcon = Rcon { stream, next: 1 };
        let (id, _) = rcon.send(3, RCON_PASSWORD)?;
        if id == -1 {
            return Err("RCON refused the password".into());
        }
        Ok(rcon)
    }

    fn run(&mut self, command: &str) -> Result<String, String> {
        Ok(self.send(2, command)?.1)
    }

    fn send(&mut self, kind: i32, body: &str) -> Result<(i32, String), String> {
        let id = self.next;
        self.next += 1;
        let mut packet = Vec::with_capacity(body.len() + 14);
        packet.extend_from_slice(&((body.len() + 10) as i32).to_le_bytes());
        packet.extend_from_slice(&id.to_le_bytes());
        packet.extend_from_slice(&kind.to_le_bytes());
        packet.extend_from_slice(body.as_bytes());
        packet.extend_from_slice(&[0, 0]);
        self.stream.write_all(&packet).map_err(|e| format!("RCON: {e}"))?;
        let mut size = [0u8; 4];
        self.stream.read_exact(&mut size).map_err(|e| format!("RCON: {e}"))?;
        let mut data = vec![0u8; i32::from_le_bytes(size).max(10) as usize];
        self.stream.read_exact(&mut data).map_err(|e| format!("RCON: {e}"))?;
        let got = i32::from_le_bytes([data[0], data[1], data[2], data[3]]);
        Ok((got, String::from_utf8_lossy(&data[8..data.len() - 2]).to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server that ends with code 0 before its marker: the error tells its crash report and its last error lines.
    #[test]
    fn a_server_stopping_tells_why() {
        let dir = std::env::temp_dir().join(format!("railworld-why-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("crash-reports")).unwrap();
        let log = dir.join("server.log");
        std::fs::write(
            &log,
            "[12:00:00] [main/INFO] [fml/]: Loading mods\n\
             [12:00:01] [main/ERROR] [fml/]: Mod copycats failed to load\n\
             java.lang.NullPointerException: values is null\n\
             [12:00:02] [main/INFO] [minecraft/]: Stopping server\n",
        )
        .unwrap();
        let child = Command::new(if cfg!(windows) { "cmd" } else { "true" }).args(if cfg!(windows) { &["/C", "exit 0"][..] } else { &[][..] }).spawn().unwrap();
        let started = std::time::SystemTime::now() - Duration::from_secs(5);
        std::fs::write(dir.join("crash-reports").join("crash-1-fml.txt"), "---- Minecraft Crash Report ----\nDescription: Mod loading failures have occurred\n\njava.lang.ExceptionInInitializerError\n").unwrap();
        let mut srv = Server { child, log, rcon: None, rcon_port: 0, read_to: 0, cancel: dir.join("cancel"), started };
        std::thread::sleep(Duration::from_millis(300));
        let err = srv.wait_for("Done (", Duration::from_secs(10), &mut |_| {}).unwrap_err();
        assert!(err.starts_with("the server stopped (exit"), "{err}");
        assert!(err.contains("crash-1-fml.txt: Description: Mod loading failures have occurred java.lang.ExceptionInInitializerError"), "{err}");
        assert!(err.contains("Mod copycats failed to load") && err.contains("NullPointerException"), "{err}");
        assert!(!err.contains("Loading mods"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! The generator as a service: jobs come in over HTTP, wait in a queue and run a few at a time, each on its own
//! server; their status and their worlds are fetched over HTTP as well. The same service runs on the machine of
//! whoever uses the app, or on a server with more power.
//!
//! GET  /health                   the service is up, and what it builds
//! GET  /jobs                     all jobs, newest first
//! POST /jobs                     a new job from parameters (JSON); answers its status
//! GET  /jobs/{id}                a job's status
//! POST /jobs/{id}/cancel         stops a job, waiting or running
//! GET  /jobs/{id}/world.zip      the finished world
//! GET  /jobs/{id}/mods.zip       the mods to play it with
//! GET  /jobs/{id}/plan.txt       railgen's account of the network
//! GET  /jobs/{id}/preview.json   railgen's picture of it: terrain, stations, tracks by kind, bridges and tunnels
//!
//! With a token every request needs `Authorization: Bearer <token>`.

use crate::job::{self, Env, State, Status};
use serde_json::json;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use tiny_http::{Header, Method, Request, Response, Server};

struct Queue {
    waiting: Mutex<VecDeque<String>>,
    ready: Condvar,
}

pub fn serve(env: Env, address: &str, parallel: usize, token: Option<String>, exit_with_stdin: bool) -> Result<(), String> {
    let env = Arc::new(env);
    let queue = Arc::new(Queue { waiting: Mutex::new(VecDeque::new()), ready: Condvar::new() });
    recover(&env.root, &queue)?;
    if exit_with_stdin {
        // Started by the app, which keeps our input open while it runs: when it ends, so does the service, and its
        // jobs are cancelled first so that no Minecraft server is left running without anyone to stop it.
        let root = env.root.clone();
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            for id in ids(&root) {
                let dir = root.join("jobs").join(&id);
                if Status::load(&dir).is_ok_and(|s| s.state == State::Running || s.state == State::Waiting) {
                    let _ = std::fs::write(dir.join(job::CANCEL), "");
                }
            }
            // The jobs see the cancel within seconds and stop their servers, which takes up to a minute.
            for _ in 0..120 {
                let running = ids(&root).iter().any(|id| Status::load(&root.join("jobs").join(id)).is_ok_and(|s| s.state == State::Running));
                if !running {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            std::process::exit(0);
        });
    }
    for _ in 0..parallel.max(1) {
        let (env, queue) = (env.clone(), queue.clone());
        std::thread::spawn(move || loop {
            let id = {
                let mut waiting = queue.waiting.lock().unwrap();
                loop {
                    if let Some(id) = waiting.pop_front() {
                        break id;
                    }
                    waiting = queue.ready.wait(waiting).unwrap();
                }
            };
            let dir = env.root.join("jobs").join(&id);
            if let Err(e) = job::run(&dir, &env) {
                eprintln!("job {id}: {e}");
            }
        });
    }
    let server = Server::http(address).map_err(|e| format!("{address}: {e}"))?;
    println!("railworld serves on http://{address}, {parallel} job(s) at a time, jobs in {}", env.root.join("jobs").display());
    for mut request in server.incoming_requests() {
        // Parameters are small; anything larger is not a job.
        let mut body = String::new();
        let _ = std::io::Read::read_to_string(&mut std::io::Read::take(request.as_reader(), 64 * 1024), &mut body);
        let reply = handle(&request, &body, &env, &queue, token.as_deref());
        let _ = match reply {
            Reply::Json(code, body) => request.respond(with_headers(Response::from_string(body.to_string()).with_status_code(code), "application/json")),
            Reply::File(path, kind) => match std::fs::File::open(&path) {
                Ok(file) => {
                    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let disposition = Header::from_bytes("Content-Disposition", format!("attachment; filename=\"{name}\"")).unwrap();
                    request.respond(with_headers(Response::from_file(file), kind).with_header(disposition))
                }
                Err(e) => request.respond(with_headers(Response::from_string(json!({"error": e.to_string()}).to_string()).with_status_code(404), "application/json")),
            },
            Reply::Empty => request.respond(with_headers(Response::empty(204), "text/plain")),
        };
    }
    Ok(())
}

/// Jobs left waiting when the service last stopped wait again; those it stopped in the middle failed.
fn recover(root: &Path, queue: &Queue) -> Result<(), String> {
    let jobs = root.join("jobs");
    std::fs::create_dir_all(&jobs).map_err(|e| format!("{}: {e}", jobs.display()))?;
    for id in ids(root) {
        let dir = jobs.join(&id);
        let Ok(mut status) = Status::load(&dir) else { continue };
        match status.state {
            State::Waiting => queue.waiting.lock().unwrap().push_back(id),
            State::Running => {
                status.state = State::Failed;
                status.error = Some("the service stopped while the job ran".into());
                status.save(&dir);
            }
            _ => {}
        }
    }
    Ok(())
}

/// The ids of all jobs, oldest first.
fn ids(root: &Path) -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(root.join("jobs"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("job.json").exists())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    ids.sort();
    ids
}

enum Reply {
    Json(u16, serde_json::Value),
    File(PathBuf, &'static str),
    Empty,
}

fn with_headers<R: std::io::Read>(response: Response<R>, kind: &str) -> Response<R> {
    // The app's page, local or not, may call the service.
    response
        .with_header(Header::from_bytes("Content-Type", kind).unwrap())
        .with_header(Header::from_bytes("Access-Control-Allow-Origin", "*").unwrap())
        .with_header(Header::from_bytes("Access-Control-Allow-Headers", "Authorization, Content-Type").unwrap())
        .with_header(Header::from_bytes("Access-Control-Allow-Methods", "GET, POST, OPTIONS").unwrap())
}

fn error(code: u16, message: impl Into<String>) -> Reply {
    Reply::Json(code, json!({"error": message.into()}))
}

fn handle(request: &Request, body: &str, env: &Env, queue: &Queue, token: Option<&str>) -> Reply {
    if *request.method() == Method::Options {
        return Reply::Empty;
    }
    if let Some(token) = token {
        let given = request.headers().iter().find(|h| h.field.equiv("Authorization")).map(|h| h.value.as_str().to_string());
        if given.as_deref() != Some(&format!("Bearer {token}")) {
            return error(401, "a valid token is needed");
        }
    }
    let path = request.url().split('?').next().unwrap_or("").trim_end_matches('/').to_string();
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let jobs = env.root.join("jobs");
    // An id is digits and dashes only: nothing that reaches outside the jobs folder.
    let valid = |id: &str| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit() || c == '-') && jobs.join(id).join("job.json").exists();
    match (request.method(), parts.as_slice()) {
        (Method::Get, ["health"]) => Reply::Json(200, json!({"ok": true, "minecraft": "1.21.1", "neoforge": crate::server::NEOFORGE})),
        (Method::Get, ["jobs"]) => {
            let list: Vec<serde_json::Value> = ids(&env.root)
                .iter()
                .rev()
                .filter_map(|id| Status::load(&jobs.join(id)).ok())
                .map(|s| serde_json::to_value(s).unwrap())
                .collect();
            Reply::Json(200, json!(list))
        }
        (Method::Post, ["jobs"]) => {
            let params: serde_json::Value = if body.trim().is_empty() {
                json!({})
            } else {
                match serde_json::from_str(&body) {
                    Ok(v) => v,
                    Err(e) => return error(400, format!("parameters are no JSON: {e}")),
                }
            };
            match job::create(&env.root, &params) {
                Ok((id, dir)) => {
                    queue.waiting.lock().unwrap().push_back(id);
                    queue.ready.notify_one();
                    Reply::Json(201, serde_json::to_value(Status::load(&dir).unwrap()).unwrap())
                }
                Err(e) => error(400, e),
            }
        }
        (Method::Get, ["jobs", id]) if valid(id) => Reply::Json(200, serde_json::to_value(Status::load(&jobs.join(id)).unwrap()).unwrap()),
        (Method::Post, ["jobs", id, "cancel"]) if valid(id) => {
            let dir = jobs.join(id);
            let _ = std::fs::write(dir.join(job::CANCEL), "");
            // A job still waiting is taken out of the queue at once.
            let mut waiting = queue.waiting.lock().unwrap();
            if let Some(at) = waiting.iter().position(|w| w == id) {
                waiting.remove(at);
                if let Ok(mut status) = Status::load(&dir) {
                    status.state = State::Failed;
                    status.error = Some("cancelled".into());
                    status.save(&dir);
                }
            }
            Reply::Json(200, serde_json::to_value(Status::load(&dir).unwrap()).unwrap())
        }
        (Method::Get, ["jobs", id, file]) if valid(id) => {
            let dir = jobs.join(id);
            let status = Status::load(&dir).unwrap();
            match *file {
                "world.zip" => status.world_zip.map_or(error(404, "the world is not done yet"), |p| Reply::File(p, "application/zip")),
                "mods.zip" => status.mods.map_or(error(404, "the world is not done yet"), |p| Reply::File(p, "application/zip")),
                "plan.txt" => Reply::File(dir.join("plan.txt"), "text/plain; charset=utf-8"),
                // railgen's picture of the plan, there from the plan step on.
                "preview.json" => {
                    let path = dir.join("server/world/rail_preview.json");
                    if path.exists() { Reply::File(path, "application/json") } else { error(404, "the plan is not done yet") }
                }
                _ => error(404, "no such file"),
            }
        }
        _ => error(404, "no such resource"),
    }
}

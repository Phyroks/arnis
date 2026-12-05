//! The finished world as a zip, its folder named after the world, ready to put into a game's saves.

use std::io::Write;
use std::path::Path;

/// Files of a world that only matter while a server runs it.
const SKIP: [&str; 1] = ["session.lock"];

pub fn zip_world(world: &Path, name: &str, out: &Path) -> Result<(), String> {
    let file = std::fs::File::create(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let mut stack = vec![world.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let rel = path.strip_prefix(world).unwrap().to_string_lossy().replace('\\', "/");
            if SKIP.contains(&rel.as_str()) {
                continue;
            }
            if path.is_dir() {
                zip.add_directory(format!("{name}/{rel}/"), options).map_err(|e| e.to_string())?;
                stack.push(path);
            } else {
                zip.start_file(format!("{name}/{rel}"), options).map_err(|e| e.to_string())?;
                zip.write_all(&std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?).map_err(|e| e.to_string())?;
            }
        }
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

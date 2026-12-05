fn main() {
    // The build's commit and its time, to compare with a server's railworld and with the newest release.
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    println!("cargo:rustc-env=RAILWORLD_COMMIT={}", git(&["rev-parse", "--short=10", "HEAD"]).unwrap_or_else(|| "unknown".into()));
    // The service it brings along last changed then: a server's older than that is outdated.
    println!("cargo:rustc-env=RAILWORLD_BUILT={}", git(&["log", "-1", "--format=%ct", "--", "../railworld/src", "../railworld/Cargo.toml", "../railworld/Cargo.lock", "../railgen/src", "../railgen/Cargo.toml"]).unwrap_or_else(|| "0".into()));
    // And the app as a whole, to compare with the newest release.
    println!("cargo:rustc-env=STUDIO_BUILT={}", git(&["log", "-1", "--format=%ct", "--", "src", "ui", "Cargo.toml", "tauri.conf.json", "../railworld/src", "../railworld/Cargo.toml", "../railgen/src", "../railgen/Cargo.toml"]).unwrap_or_else(|| "0".into()));
    println!("cargo:rerun-if-changed=../.git/HEAD");
    println!("cargo:rerun-if-changed=../.git/refs/heads");
    tauri_build::build()
}

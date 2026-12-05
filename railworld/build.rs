//! The build's place in the repository: its commit and that commit's time, for the service to tell the app, which
//! compares them with its own to say when a server runs an older railworld.

fn main() {
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    println!("cargo:rustc-env=RAILWORLD_COMMIT={}", git(&["rev-parse", "--short=10", "HEAD"]).unwrap_or_else(|| "unknown".into()));
    // The time of the last change to the code of the service or its planner, not to its scripts or anything else.
    println!("cargo:rustc-env=RAILWORLD_BUILT={}", git(&["log", "-1", "--format=%ct", "--", "src", "Cargo.toml", "Cargo.lock", "../railgen/src", "../railgen/Cargo.toml"]).unwrap_or_else(|| "0".into()));
    println!("cargo:rerun-if-changed=../.git/HEAD");
    println!("cargo:rerun-if-changed=../.git/refs/heads");
}

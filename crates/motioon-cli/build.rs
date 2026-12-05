fn main() {
    // Embed Info.plist into the binary for the speech recognition permission (also when running unbundled).
    // The folder cargo gives when the script runs, not `env!`'s: a script compiled in another
    // checkout (a worktree since deleted) may be reused, and its paths are gone.
    let plist = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("../../resources/Info.plist");
    println!("cargo:rerun-if-changed={}", plist.display());
    println!(
        "cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__info_plist,{}",
        plist.display()
    );
}

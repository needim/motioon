use std::path::PathBuf;
use std::process::Command;

/// This crate's folder, as cargo says it when the script runs. Not `env!`: that is the folder
/// the script was compiled in, which cargo may reuse from another checkout (a worktree since
/// deleted), and its files are not there.
fn manifest_dir() -> PathBuf {
    PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
}

fn main() {
    // Embed the Info.plist into test binaries for the speech recognition permission.
    let plist = manifest_dir().join("../../resources/Info.plist");
    println!("cargo:rerun-if-changed={}", plist.display());
    println!(
        "cargo:rustc-link-arg-tests=-Wl,-sectcreate,__TEXT,__info_plist,{}",
        plist.display()
    );
    speech_helper();
}

/// Compiles the SpeechAnalyzer program (`src/speech_analyzer.swift`), which the library
/// carries in itself. Without a Swift compiler it is left empty and speech falls back to
/// the older recognizer.
fn speech_helper() {
    let source = manifest_dir().join("src/speech_analyzer.swift");
    println!("cargo:rerun-if-changed={}", source.display());
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("motioon-speech");
    let built = Command::new("xcrun")
        .args(["swiftc", "-parse-as-library", "-O", "-o"])
        .arg(&out)
        .arg(&source)
        .status()
        .is_ok_and(|s| s.success());
    if !built {
        println!(
            "cargo:warning=the SpeechAnalyzer program could not be compiled; speech uses SFSpeechRecognizer only"
        );
        std::fs::write(&out, b"").unwrap();
    }
}

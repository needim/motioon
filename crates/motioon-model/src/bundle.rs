//! Names on disk: the files and folders of a project bundle (`Name.motioon/`) and of a
//! workspace, the app's support folder, and the one way files are written there.
//!
//! Every crate that reads or writes inside a bundle takes the names from here, so a file is
//! spelled once.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The extension of a project bundle (`Name.motioon/`).
pub const PROJECT_EXTENSION: &str = "motioon";
/// The document of a project bundle.
pub const PROJECT_FILE: &str = "project.json";
/// The storyboard beside the document.
pub const STORYBOARD_FILE: &str = "storyboard.md";
/// The history of exports beside the document ([`crate::exports`]).
pub const EXPORTS_FILE: &str = "exports.json";
/// The document of a workspace folder.
pub const WORKSPACE_FILE: &str = "workspace.json";
/// The guidelines beside a workspace's document.
pub const GUIDELINES_FILE: &str = "guidelines.md";
/// A workspace's shared media files.
pub const WORKSPACE_MEDIA_DIR: &str = "media";
/// A workspace's components, one package (or legacy document) each.
pub const COMPONENTS_DIR: &str = "components";
/// A workspace's skills, one folder each with its `SKILL.md`.
pub const SKILLS_DIR: &str = "skills";
/// A skill's text, in its folder of `skills/`.
pub const SKILL_FILE: &str = "SKILL.md";
/// The file of a skill's generator, beside its [`SKILL_FILE`].
pub const SKILL_GENERATOR: &str = "generator.js";
/// A workspace's projects.
pub const PROJECTS_DIR: &str = "projects";

/// The project's custom WGSL shaders, one `<name>.wgsl` each.
pub const SHADERS_DIR: &str = "shaders";
/// Media copied into the project.
pub const ASSETS_DIR: &str = "assets";
/// Sounds taken from the sound effect bank.
pub const SFX_DIR: &str = "assets/sfx";
/// Fonts downloaded into the project.
pub const FONTS_DIR: &str = "assets/fonts";
/// What can be made again from the rest of the bundle (proxies, analysis, editor state).
pub const CACHE_DIR: &str = ".cache";
/// The editing proxies of the project's videos.
pub const PROXIES_DIR: &str = ".cache/proxies";
/// The editor assistant's conversation about the project, and what was attached to it.
pub const CHAT_DIR: &str = "chat";

/// What belongs to one copy of a project and is left out of a copy of it ([`copy_project`]):
/// its caches, its assistant's conversation and the videos made from it.
pub const BUNDLE_LOCAL: &[&str] = &[CACHE_DIR, CHAT_DIR, crate::productions::PRODUCTIONS_DIR];

/// The app's support folder under the home folder.
pub const APP_SUPPORT_IN_HOME: &str = "Library/Application Support/motioon";

/// Returns the `project.json` inside a project bundle (`Name.motioon/`), otherwise the file itself.
pub fn project_file(path: &Path) -> PathBuf {
    if path.is_dir() {
        path.join(PROJECT_FILE)
    } else {
        path.to_path_buf()
    }
}

/// The bundle folder of a project path: the bundle itself, or the folder holding the
/// `project.json` given (asset paths are relative to it). Empty for a bare file name.
pub fn bundle_dir(path: &Path) -> PathBuf {
    project_file(path)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

/// A name given to a new custom shader (its file is `shaders/<name>.wgsl`): trimmed, and only
/// lowercase letters, digits, '-' and '_' (what the shader tools take and the editor makes).
pub fn shader_name(name: &str) -> Result<&str, &'static str> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > 48
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return Err(
            "the name may only contain lowercase letters, digits, '-' and '_' (at most 48 characters)",
        );
    }
    Ok(name)
}

/// The file of the custom shader `name` in the bundle at `bundle`. A shader already in the
/// folder may have any file name (one put there by hand), but a name read from a document
/// never reaches outside `shaders/`: one with a path separator, or `.`/`..`, has no file.
pub fn shader_path(bundle: &Path, name: &str) -> Result<PathBuf, &'static str> {
    if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
        return Err("a shader's name is the name of a file in shaders/, without '/'");
    }
    Ok(bundle.join(shader_file(name)))
}

/// Where the custom shader `name` is in a bundle, as people and agents are told it
/// (`shaders/<name>.wgsl`).
pub fn shader_file(name: &str) -> String {
    format!("{SHADERS_DIR}/{name}.wgsl")
}

/// Whether an asset path (relative to the bundle) is a sound effect in `assets/sfx/` (where
/// projects kept the sounds of the old built-in bank).
pub fn is_bank_sound(path: &str) -> bool {
    path.starts_with(SFX_DIR) && path[SFX_DIR.len()..].starts_with('/')
}

/// The home folder, from `HOME` so that tests can give the app a home of its own. `None`
/// when `HOME` is not set or empty: an empty one is no folder, not the current one.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// The app's support folder (`~/Library/Application Support/motioon`). `None` without a home
/// ([`home_dir`]).
pub fn app_support_dir() -> Option<PathBuf> {
    home_dir().map(|home| home.join(APP_SUPPORT_IN_HOME))
}

/// A file name in `dir` not taken yet: `stem.ext`, else `stem-2.ext`, `stem-3.ext`, … (`ext`
/// without its dot; empty for a name without one). Each caller keeps its own rule for the
/// stem.
pub fn free_file_name(dir: &Path, stem: &str, ext: &str) -> String {
    let ext = if ext.is_empty() {
        String::new()
    } else {
        format!(".{ext}")
    };
    crate::naming::unique_id(stem, |s| dir.join(format!("{s}{ext}")).exists()) + &ext
}

/// Moves a file that is there but cannot be read out of the way, to a name of its own beside
/// it (`<stem>.unreadable.json`, numbered when taken), so what is written next does not replace
/// it; where it went. Used for the JSON files the app keeps (lists, preferences, chats).
pub fn set_aside(file: &Path) -> std::io::Result<PathBuf> {
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let ext = file.extension().unwrap_or_default().to_string_lossy();
    let dir = file.parent().unwrap_or(Path::new(""));
    let aside = dir.join(free_file_name(dir, &format!("{stem}.unreadable"), &ext));
    std::fs::rename(file, &aside)?;
    Ok(aside)
}

/// Whether a file name is one of [`write_atomic`]'s or [`copy_atomic`]'s temporary files,
/// which a copy of a folder leaves out.
pub fn is_temp_file(name: &str) -> bool {
    name.contains(".tmp-")
}

/// A temporary name beside `file`, unique per process and call, so two processes writing the
/// same file at once (the editor and `motioon mcp`) don't clobber each other.
fn temp_beside(file: &Path) -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    file.with_file_name(format!(".{name}.tmp-{}-{n}", std::process::id()))
}

/// Writes `data` to `file` atomically: to a temporary file beside it, flushed to disk, then
/// renamed over it, so a failed write leaves the previous file untouched. Nothing is written
/// when the file already holds the data, so its time stays and an outside editor does not see
/// a change that is not there.
pub fn write_atomic(file: &Path, data: impl AsRef<[u8]>) -> std::io::Result<()> {
    use std::io::Write;

    let data = data.as_ref();
    if std::fs::read(file).is_ok_and(|on_disk| on_disk == data) {
        return Ok(());
    }
    let tmp = temp_beside(file);
    let result = (|| {
        let mut out = std::fs::File::create(&tmp)?;
        out.write_all(data)?;
        // Without this a power loss right after the rename can leave an empty file.
        out.sync_all()?;
        std::fs::rename(&tmp, file)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Copies `source` to `out` atomically: `out` is either missing or the whole file.
pub fn copy_atomic(source: &Path, out: &Path) -> std::io::Result<()> {
    let tmp = temp_beside(out);
    let result = std::fs::copy(source, &tmp).and_then(|_| std::fs::rename(&tmp, out));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Copies the project bundle `from` to `to`, without what belongs to that copy alone
/// ([`BUNDLE_LOCAL`], at its top) and without temporary files of a write in progress.
pub fn copy_project(from: &Path, to: &Path) -> std::io::Result<()> {
    fn copy(from: &Path, to: &Path, top: bool) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if top && BUNDLE_LOCAL.contains(&name_str.as_ref()) {
                continue;
            }
            let target = to.join(&name);
            if entry.file_type()?.is_dir() {
                copy(&entry.path(), &target, false)?;
            } else if !is_temp_file(&name_str) {
                std::fs::copy(entry.path(), target)?;
            }
        }
        Ok(())
    }
    copy(from, to, true)
}

/// What [`DiskWatch::poll`] saw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnDisk {
    /// Neither file was written since it was last seen.
    Same,
    /// The main file is gone (deleted, or its folder moved or unmounted).
    Missing,
    /// One of the files was written by someone else.
    Changed,
}

/// The times of a document file and the file beside it (a project's storyboard, a
/// workspace's guidelines) as last seen, to notice when someone else writes them.
#[derive(Clone, Debug)]
pub struct DiskWatch {
    main: PathBuf,
    beside: PathBuf,
    seen: (Option<SystemTime>, Option<SystemTime>),
}

fn modified(file: &Path) -> Option<SystemTime> {
    std::fs::metadata(file).and_then(|m| m.modified()).ok()
}

impl DiskWatch {
    /// Watches `main` and `beside`, taking their times now as seen.
    pub fn new(main: PathBuf, beside: PathBuf) -> Self {
        let mut watch = Self {
            main,
            beside,
            seen: (None, None),
        };
        watch.seen = watch.times();
        watch
    }

    /// Watches other files, taking what is there now as not seen yet: the next
    /// [`poll`](Self::poll) reports it.
    pub fn moved_to(&mut self, main: PathBuf, beside: PathBuf) {
        self.main = main;
        self.beside = beside;
        self.seen = (None, None);
    }

    fn times(&self) -> (Option<SystemTime>, Option<SystemTime>) {
        (modified(&self.main), modified(&self.beside))
    }

    /// Takes the files as they are now as seen: after writing them ourselves.
    pub fn seen_now(&mut self) {
        self.seen = self.times();
    }

    /// Whether the files changed since last seen. Their times are taken as seen either way,
    /// so a file that cannot be read is not reported again until it is written again.
    pub fn poll(&mut self) -> OnDisk {
        let now = self.times();
        if now == self.seen {
            return OnDisk::Same;
        }
        self.seen = now;
        if now.0.is_none() {
            OnDisk::Missing
        } else {
            OnDisk::Changed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("motioon-bundle-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_copy_of_a_project_leaves_out_what_belongs_to_the_original_only() {
        let root = scratch("copy");
        let from = root.join("a.motioon");
        for dir in ["productions/x", ".cache", "chat", "assets/chat"] {
            std::fs::create_dir_all(from.join(dir)).unwrap();
        }
        std::fs::write(from.join(PROJECT_FILE), "{}").unwrap();
        std::fs::write(from.join("assets/logo.png"), "png").unwrap();
        std::fs::write(from.join("assets/chat/frame.png"), "png").unwrap();
        std::fs::write(from.join(".project.json.tmp-1-0"), "").unwrap();
        let to = root.join("b.motioon");
        copy_project(&from, &to).unwrap();
        assert!(to.join("assets/logo.png").is_file());
        assert!(to.join(PROJECT_FILE).is_file());
        // A folder of the user's named like one of them, deeper in, is theirs.
        assert!(to.join("assets/chat/frame.png").is_file());
        for gone in ["productions", ".cache", "chat", ".project.json.tmp-1-0"] {
            assert!(!to.join(gone).exists(), "{gone}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn only_paths_inside_the_sfx_folder_are_bank_sounds() {
        assert!(is_bank_sound("assets/sfx/whoosh.flac"));
        assert!(!is_bank_sound("assets/sfxtra/whoosh.flac"));
        assert!(!is_bank_sound("sfx/whoosh.flac"));
        assert!(!is_bank_sound("assets/whoosh.flac"));
    }

    #[test]
    fn an_atomic_write_leaves_no_temporary_file_and_skips_the_same_text() {
        let dir = scratch("write");
        let file = dir.join("a.json");
        write_atomic(&file, "one").unwrap();
        let first = std::fs::metadata(&file).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_atomic(&file, "one").unwrap();
        assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), first);
        write_atomic(&file, b"two").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two");
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, ["a.json"]);
    }

    #[test]
    fn a_disk_watch_reports_a_write_by_someone_else_once() {
        let dir = scratch("watch");
        let main = dir.join("project.json");
        std::fs::write(&main, "a").unwrap();
        let mut watch = DiskWatch::new(main.clone(), dir.join("storyboard.md"));
        assert_eq!(watch.poll(), OnDisk::Same);
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("storyboard.md"), "b").unwrap();
        assert_eq!(watch.poll(), OnDisk::Changed);
        assert_eq!(watch.poll(), OnDisk::Same);
        std::fs::remove_file(&main).unwrap();
        assert_eq!(watch.poll(), OnDisk::Missing);
    }

    #[test]
    fn a_shader_name_stays_a_file_of_the_shaders_folder() {
        let b = Path::new("/p.motioon");
        assert_eq!(shader_name(" glow-2 "), Ok("glow-2"));
        assert!(shader_name("Glow 2").is_err());
        assert!(shader_name("../x").is_err());
        assert_eq!(
            shader_path(b, "Glow 2"),
            Ok(PathBuf::from("/p.motioon/shaders/Glow 2.wgsl"))
        );
        assert!(shader_path(b, "../../etc/x").is_err());
        assert!(shader_path(b, "..").is_err());
        assert!(shader_path(b, "").is_err());
    }
}

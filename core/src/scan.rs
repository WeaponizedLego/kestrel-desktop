//! Finds photos and videos, and lists everything it leaves alone.

use std::path::{Path, PathBuf};

use chrono::NaiveDateTime;
use nom_exif::MediaParser;
use serde::Serialize;
use ts_rs::TS;
use walkdir::{DirEntry, WalkDir};

use crate::files::{self, Stamp};
use crate::jobs::SET_ASIDE_FOLDER;
use crate::progress::{Monitor, Phase};
use crate::relpath::RelPath;
use crate::{taken, workers};

const PHOTOS: &[&str] = &[
    "jpg", "jpeg", "jpe", "png", "gif", "bmp", "tif", "tiff", "webp", "heic", "heif", "avif",
    "dng", "cr2", "cr3", "crw", "nef", "nrw", "arw", "srf", "sr2", "orf", "rw2", "raf", "pef",
    "srw", "iiq",
];
const VIDEOS: &[&str] = &[
    "mp4", "mov", "m4v", "avi", "mkv", "wmv", "mpg", "mpeg", "mts", "m2ts", "3gp", "3g2", "webm",
    "mod", "vob", "flv",
];
/// Files that describe the photo or video they are named after.
const COMPANIONS: &[&str] = &["xmp", "aae", "thm"];

/// Libraries that belong to another program and break if a file goes missing.
const MANAGED_LIBRARIES: &[&str] =
    &["photoslibrary", "migratedphotolibrary", "aplibrary", "photolibrary", "lrdata", "lrlibrary"];

/// Folders the operating system keeps for itself.
const SYSTEM_FOLDERS: &[&str] = &[
    "$recycle.bin",
    "system volume information",
    ".trashes",
    ".trash",
    ".spotlight-v100",
    ".fseventsd",
    ".documentrevisions-v100",
    ".temporaryitems",
];

/// Folders at the top of a drive that hold programs. Their pictures are buttons
/// and icons, and the programs break without them.
const PROGRAM_FOLDERS: &[&str] = &[
    "windows",
    "windows.old",
    "program files",
    "program files (x86)",
    "programdata",
    "system",
    "library",
    "applications",
    "usr",
    "opt",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Photo,
    Video,
    Companion,
}

#[derive(Debug, Clone)]
pub struct FoundFile {
    pub path: RelPath,
    pub kind: Kind,
    pub stamp: Stamp,
    pub taken: Option<NaiveDateTime>,
}

impl FoundFile {
    /// The name without its ending. `IMG_1.jpg.xmp` describes `IMG_1.jpg`.
    pub fn stem(&self) -> &str {
        let ending = |name: &str| name.rfind('.').filter(|dot| *dot > 0).unwrap_or(name.len());
        let name = self.path.file_name();
        let stem = &name[..ending(name)];
        if self.kind == Kind::Companion && has_media_extension(stem) {
            &stem[..ending(stem)]
        } else {
            stem
        }
    }

    /// The same for files that belong together, such as a photo, its live video
    /// and its edits.
    pub fn group(&self) -> (RelPath, String) {
        (self.path.parent(), self.stem().to_lowercase())
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct LeftAlone {
    pub path: String,
    pub reason: String,
}

#[derive(Debug)]
pub struct Scan {
    pub root: PathBuf,
    pub files: Vec<FoundFile>,
    pub left_alone: Vec<LeftAlone>,
}

#[derive(Debug, thiserror::Error)]
pub enum OffLimits {
    #[error("{} belongs to another photo program, which would break. Choose a folder outside it.", files::display(.0))]
    ManagedLibrary(PathBuf),
    #[error("{} holds programs, not photos. Choose another folder.", files::display(.0))]
    Programs(PathBuf),
    #[error("{} holds originals that Kestrel set aside. Choose another folder.", files::display(.0))]
    SetAside(PathBuf),
}

/// Refuses folders, for reading from or writing to, that are not the user's own
/// to reorganise. `path` must be canonical.
pub fn ensure_allowed(path: &Path) -> Result<(), OffLimits> {
    for folder in path.ancestors() {
        if MANAGED_LIBRARIES.contains(&extension(folder).as_str()) {
            return Err(OffLimits::ManagedLibrary(folder.to_path_buf()));
        }
        if is_program_folder(folder) {
            return Err(OffLimits::Programs(folder.to_path_buf()));
        }
        if folder.file_name().is_some_and(|name| name == SET_ASIDE_FOLDER) {
            return Err(OffLimits::SetAside(folder.to_path_buf()));
        }
    }
    Ok(())
}

/// `None` when cancelled. `root` must be canonical.
pub fn scan(root: &Path, monitor: &Monitor) -> Result<Option<Scan>, OffLimits> {
    ensure_allowed(root)?;
    Ok(find_all(root, monitor))
}

fn find_all(root: &Path, monitor: &Monitor) -> Option<Scan> {
    let mut scan = Scan { root: root.to_path_buf(), files: Vec::new(), left_alone: Vec::new() };
    let mut entries = WalkDir::new(root).sort_by_file_name().into_iter();
    while let Some(entry) = entries.next() {
        if monitor.is_cancelled() {
            return None;
        }
        match entry {
            Ok(entry) if entry.file_type().is_dir() => {
                if entry.depth() > 0 && !scan.should_enter(&entry) {
                    entries.skip_current_dir();
                }
            }
            Ok(entry) => scan.add(&entry),
            Err(error) => {
                let path = error.path().unwrap_or(root).to_path_buf();
                scan.leave_alone(&path, &format!("Could not be read: {error}"));
            }
        }
        monitor.report(Phase::Finding, scan.files.len(), None);
    }
    read_dates(&mut scan, monitor)?;
    Some(scan)
}

impl Scan {
    fn should_enter(&mut self, entry: &DirEntry) -> bool {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if name == SET_ASIDE_FOLDER.to_lowercase() || SYSTEM_FOLDERS.contains(&name.as_str()) {
            return false;
        }
        if is_program_folder(entry.path()) || is_program_data(entry.path()) {
            self.leave_alone(entry.path(), "This belongs to the programs on this computer.");
            return false;
        }
        if MANAGED_LIBRARIES.contains(&extension(entry.path()).as_str()) {
            self.leave_alone(entry.path(), "This library is managed by another photo program.");
            return false;
        }
        true
    }

    fn add(&mut self, entry: &DirEntry) {
        if !entry.file_type().is_file() {
            return self.leave_alone(entry.path(), "This is a link to somewhere else.");
        }
        let extension = extension(entry.path());
        let kind = match extension.as_str() {
            e if PHOTOS.contains(&e) => Kind::Photo,
            e if VIDEOS.contains(&e) => Kind::Video,
            e if COMPANIONS.contains(&e) => Kind::Companion,
            _ => return self.leave_alone(entry.path(), "Not a photo or video Kestrel knows."),
        };
        let Some(path) = RelPath::from_disk(&self.root, entry.path()) else {
            return self.leave_alone(entry.path(), "The name contains unreadable characters.");
        };
        match Stamp::read(entry.path()) {
            Ok(stamp) => self.files.push(FoundFile { path, kind, stamp, taken: None }),
            Err(error) => self.leave_alone(entry.path(), &error.to_string()),
        }
    }

    fn leave_alone(&mut self, path: &Path, reason: &str) {
        self.left_alone.push(LeftAlone { path: files::display(path), reason: reason.to_owned() });
    }
}

fn lower_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().to_lowercase()
}

fn is_program_folder(path: &Path) -> bool {
    path.parent().is_some_and(|parent| parent.parent().is_none())
        && PROGRAM_FOLDERS.contains(&lower_name(path).as_str())
}

/// What programs store for one user, and macOS programs themselves.
fn is_program_data(path: &Path) -> bool {
    lower_name(path) == "appdata"
        || extension(path) == "app"
        || (lower_name(path) == "library" && path.join("Application Support").is_dir())
}

fn extension(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

/// Whether a name ends like a photo or video, as in `IMG_1.jpg` + `.xmp`.
fn has_media_extension(name: &str) -> bool {
    let extension = extension(Path::new(name));
    PHOTOS.contains(&extension.as_str()) || VIDEOS.contains(&extension.as_str())
}

fn read_dates(scan: &mut Scan, monitor: &Monitor) -> Option<()> {
    let root = &scan.root;
    let dates =
        workers::map(&scan.files, Phase::Dating, monitor, MediaParser::new, |parser, file| {
            if file.kind == Kind::Companion {
                return None;
            }
            taken::taken_at(&file.path.on_disk(root), parser)
        })?;
    for (file, taken) in scan.files.iter_mut().zip(dates) {
        file.taken = taken;
    }
    Some(())
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn programs_are_left_alone_but_family_folders_with_those_names_are_not() {
        #[cfg(windows)]
        let drive = Path::new(r"\\?\C:\");
        #[cfg(not(windows))]
        let drive = Path::new("/");
        for name in ["Windows", "Program Files", "Library"] {
            let inside = drive.join(name).join("Web/Wallpaper");
            assert!(matches!(ensure_allowed(&inside), Err(OffLimits::Programs(_))), "{name}");
            assert!(ensure_allowed(&drive.join("Photos").join(name)).is_ok(), "{name}");
        }

        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let files = ["AppData/icon.png", "Chat.app/icon.png", "Library/a.jpg"];
        for name in files.iter().chain(&["glen/Library/Application Support/x/icon.png"]) {
            fs::create_dir_all(root.join(name).parent().unwrap()).unwrap();
            fs::write(root.join(name), "x").unwrap();
        }
        let cancelled = AtomicBool::new(false);
        let monitor = Monitor { report: &|_| {}, cancelled: &cancelled };
        let result = scan(&root, &monitor).unwrap().unwrap();
        let found: Vec<_> = result.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(found, ["Library/a.jpg"]);
        assert_eq!(result.left_alone.len(), 3);
    }

    #[test]
    fn another_programs_library_is_never_opened_up() {
        for path in ["/p/Mine.photoslibrary", "/p/Mine.PhotosLibrary/originals/0"] {
            assert!(matches!(ensure_allowed(Path::new(path)), Err(OffLimits::ManagedLibrary(_))));
        }
        let aside = Path::new("/p").join(SET_ASIDE_FOLDER).join("2026");
        assert!(matches!(ensure_allowed(&aside), Err(OffLimits::SetAside(_))));
        assert!(ensure_allowed(Path::new("/p/Mum's photos")).is_ok());
    }

    #[test]
    fn finds_media_and_reports_what_it_leaves() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let set_aside = format!("{SET_ASIDE_FOLDER}/job/old.jpg");
        for name in [
            "a/IMG_20040712.JPG",
            "a/IMG_20040712.xmp",
            "a/notes.doc",
            "clip.mov",
            &set_aside,
            "Mine.photoslibrary/originals/x.heic",
            "$RECYCLE.BIN/y.jpg",
        ] {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"not really media").unwrap();
        }

        let cancelled = AtomicBool::new(false);
        let monitor = Monitor { report: &|_| {}, cancelled: &cancelled };
        let result = scan(&root, &monitor).unwrap().unwrap();

        let found: Vec<_> = result.files.iter().map(|f| (f.path.as_str(), f.kind)).collect();
        assert_eq!(
            found,
            [
                ("a/IMG_20040712.JPG", Kind::Photo),
                ("a/IMG_20040712.xmp", Kind::Companion),
                ("clip.mov", Kind::Video),
            ]
        );
        assert_eq!(result.files[0].taken.unwrap().to_string(), "2004-07-12 00:00:00");
        let left: Vec<_> = result.left_alone.iter().map(|l| l.path.as_str()).collect();
        assert_eq!(left.len(), 2, "{left:?}");
        assert!(left.iter().any(|path| path.ends_with("notes.doc")));
        assert!(left.iter().any(|path| path.ends_with("Mine.photoslibrary")));

        cancelled.store(true, Ordering::Relaxed);
        assert!(scan(&root, &monitor).unwrap().is_none());
    }
}

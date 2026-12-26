//! The only code that changes the user's files. See `docs/safety.md`.
#![allow(clippy::disallowed_methods)]

use std::fs::{self, File, FileTimes, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use blake3::{Hash, Hasher};

const CHUNK: usize = 1 << 20;

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("Could not {action} {}: {source}", display(path))]
    Io { action: &'static str, path: PathBuf, source: io::Error },
    #[error("{} changed after Kestrel looked at it, so it was left alone.", display(.0))]
    Changed(PathBuf),
    #[error("The copy of {} did not match the original, so the copy was thrown away.", display(.0))]
    CopyMismatch(PathBuf),
    #[error("{} is already in use by a different file. Nothing was replaced.", display(.0))]
    NameTaken(PathBuf),
    #[error("{} no longer matches what was copied, so nothing was deleted.", display(.0))]
    NotSafeToDelete(PathBuf),
    #[error("The copy {} is gone, so the original was left alone. Try again to copy it once more.", display(.0))]
    CopyGone(PathBuf),
}

impl FileError {
    pub fn is_disk_full(&self) -> bool {
        matches!(self, Self::Io { source, .. } if source.kind() == io::ErrorKind::StorageFull)
    }
}

/// Adds what was being done, and to which file, to an I/O error.
fn while_doing(action: &'static str, path: &Path) -> impl FnOnce(io::Error) -> FileError {
    let path = path.to_path_buf();
    move |source| FileError::Io { action, path, source }
}

/// A path as people expect to read it, without Windows' `\\?\` prefix.
pub fn display(path: &Path) -> String {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned(),
    }
}

/// What a file looked like, to notice if it changes under us.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    /// Nanoseconds since 1970, negative before.
    pub modified_ns: i64,
}

impl Stamp {
    pub fn of(metadata: &Metadata) -> io::Result<Self> {
        Ok(Self { size: metadata.len(), modified_ns: to_ns(metadata.modified()?) })
    }

    pub fn read(path: &Path) -> Result<Self, FileError> {
        fs::symlink_metadata(path)
            .and_then(|metadata| Self::of(&metadata))
            .map_err(while_doing("look at", path))
    }
}

fn to_ns(time: SystemTime) -> i64 {
    let clamp = |nanos: u128| i64::try_from(nanos).unwrap_or(i64::MAX);
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => clamp(after.as_nanos()),
        Err(before) => -clamp(before.duration().as_nanos()),
    }
}

/// Whether anything has this name, including a broken link.
pub fn exists(path: &Path) -> Result<bool, FileError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(while_doing("look for", path)(error)),
    }
}

/// Copies `source` to `destination` and proves the copy is good.
///
/// `partial` is a name in the destination folder that belongs to this copy
/// alone. A leftover from an interrupted attempt under that name is replaced.
/// If `destination` already holds the same bytes, it counts as the copy.
pub fn copy_verified(
    source: &Path,
    expected: Stamp,
    destination: &Path,
    partial: &Path,
) -> Result<Hash, FileError> {
    if exists(destination)? {
        return adopt_existing(source, expected, destination);
    }
    create_folder(destination.parent())?;
    if exists(partial)? {
        fs::remove_file(partial).map_err(while_doing("clear an unfinished copy", partial))?;
    }
    let result = write_partial(source, expected, partial)
        .and_then(|hash| rename_exclusive(partial, destination).map(|()| hash));
    if result.is_err() {
        // Best effort: a leftover is harmless and is cleared on the next try.
        let _ = fs::remove_file(partial);
    }
    result
}

fn adopt_existing(source: &Path, expected: Stamp, destination: &Path) -> Result<Hash, FileError> {
    if !is_separate_file(destination, source)? {
        return Err(FileError::NameTaken(destination.to_path_buf()));
    }
    let hash = hash_from_disk(source)?;
    if hash != hash_from_disk(destination)? {
        return Err(FileError::NameTaken(destination.to_path_buf()));
    }
    ensure_unchanged(source, expected)?;
    Ok(hash)
}

fn write_partial(source: &Path, expected: Stamp, partial: &Path) -> Result<Hash, FileError> {
    let mut input = File::open(source).map_err(while_doing("open", source))?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(partial)
        .map_err(while_doing("create", partial))?;
    #[cfg(target_os = "macos")]
    uncached::bypass_cache(&output).map_err(while_doing("create", partial))?;

    let mut hasher = Hasher::new();
    let mut buffer = vec![0; CHUNK];
    loop {
        let count = input.read(&mut buffer).map_err(while_doing("read", source))?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        output.write_all(&buffer[..count]).map_err(while_doing("write", partial))?;
    }
    let metadata = input.metadata().map_err(while_doing("look at", source))?;
    output.set_times(times_of(&metadata)).map_err(while_doing("date", partial))?;
    output.sync_all().map_err(while_doing("finish writing", partial))?;
    drop(output);
    #[cfg(test)]
    tests::damage_if_asked(partial);

    let hash = hasher.finalize();
    if hash_from_disk(partial)? != hash {
        return Err(FileError::CopyMismatch(source.to_path_buf()));
    }
    ensure_unchanged(source, expected)?;
    Ok(hash)
}

fn times_of(metadata: &Metadata) -> FileTimes {
    let mut times = FileTimes::new();
    if let Ok(modified) = metadata.modified() {
        times = times.set_modified(modified);
    }
    #[cfg(windows)]
    if let Ok(created) = metadata.created() {
        times = std::os::windows::fs::FileTimesExt::set_created(times, created);
    }
    #[cfg(target_os = "macos")]
    if let Ok(created) = metadata.created() {
        times = std::os::macos::fs::FileTimesExt::set_created(times, created);
    }
    times
}

fn ensure_unchanged(path: &Path, expected: Stamp) -> Result<(), FileError> {
    if Stamp::read(path)? == expected {
        Ok(())
    } else {
        Err(FileError::Changed(path.to_path_buf()))
    }
}

/// Whether `copy` is a file of its own, and not a link to `original`. Deleting
/// the original of a link would delete the only bytes there are.
fn is_separate_file(copy: &Path, original: &Path) -> Result<bool, FileError> {
    let look =
        || Ok(fs::symlink_metadata(copy)?.is_file() && !same_file::is_same_file(copy, original)?);
    look().map_err(while_doing("look at", copy))
}

/// A quick check that a verified copy is still there. Deleting does the full one.
pub fn ensure_copy_present(copy: &Path, size: u64) -> Result<(), FileError> {
    if exists(copy)? && Stamp::read(copy)?.size == size {
        Ok(())
    } else {
        Err(FileError::CopyGone(copy.to_path_buf()))
    }
}

/// Moves an original out of the way on its own drive. Fails, changing nothing,
/// if it was edited since it was copied.
pub fn set_aside(original: &Path, expected: Stamp, aside: &Path) -> Result<(), FileError> {
    ensure_unchanged(original, expected)?;
    create_folder(aside.parent())?;
    rename_exclusive(original, aside)
}

pub fn create_folder(folder: Option<&Path>) -> Result<(), FileError> {
    match folder {
        Some(folder) => {
            fs::create_dir_all(folder).map_err(while_doing("create the folder", folder))
        }
        None => Ok(()),
    }
}

/// Puts a set-aside original back where it came from.
pub fn restore(aside: &Path, original: &Path) -> Result<(), FileError> {
    create_folder(original.parent())?;
    rename_exclusive(aside, original)
}

/// Permanently deletes a set-aside original, after reading both it and its copy
/// in full to prove they still hold the bytes that were verified.
pub fn delete_original(aside: &Path, copy: &Path, expected: Hash) -> Result<(), FileError> {
    if !is_separate_file(copy, aside)? {
        return Err(FileError::NotSafeToDelete(copy.to_path_buf()));
    }
    ensure_holds(copy, expected)?;
    ensure_holds(aside, expected)?;
    fs::remove_file(aside).map_err(while_doing("delete", aside))
}

pub fn ensure_holds(path: &Path, expected: Hash) -> Result<(), FileError> {
    if hash_from_disk(path)? == expected {
        Ok(())
    } else {
        Err(FileError::NotSafeToDelete(path.to_path_buf()))
    }
}

/// Removes `folder` and the folders inside it, as long as they are empty.
/// Anything that still holds a file stays.
pub fn remove_empty_folders(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            remove_empty_folders(&entry.path());
        }
    }
    remove_folder_if_empty(folder);
}

pub fn remove_folder_if_empty(folder: &Path) {
    // `remove_dir` refuses to remove a folder that is not empty.
    let _ = fs::remove_dir(folder);
}

/// Hashes what is on the drive, not what the operating system remembers
/// writing. Otherwise a failing drive could pass verification.
pub fn hash_from_disk(path: &Path) -> Result<Hash, FileError> {
    let read = while_doing("read", path);
    match uncached::hash(path) {
        // Some network and virtual drives do not support uncached reads. Any
        // other error is a failing drive, which the cache would hide.
        Err(error) if uncached::is_unsupported(&error) => File::open(path)
            .and_then(|file| Ok(Hasher::new().update_reader(file)?.finalize()))
            .map_err(read),
        result => result.map_err(read),
    }
}

#[cfg(windows)]
mod uncached {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::{
        ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED,
    };
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_NO_BUFFERING;

    /// Uncached reads need a buffer aligned to the drive's sector size, which is
    /// at most this on any drive in use.
    const ALIGNMENT: usize = 4096;

    pub fn is_unsupported(error: &io::Error) -> bool {
        let codes = [ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED];
        error.raw_os_error().is_some_and(|code| codes.contains(&code.cast_unsigned()))
    }

    pub fn hash(path: &Path) -> io::Result<Hash> {
        let mut file =
            OpenOptions::new().read(true).custom_flags(FILE_FLAG_NO_BUFFERING).open(path)?;
        let size = file.metadata()?.len();
        let mut storage = vec![0; CHUNK + ALIGNMENT];
        let start = storage.as_ptr().align_offset(ALIGNMENT);
        let buffer = &mut storage[start..start + CHUNK];

        let mut hasher = Hasher::new();
        // Stops on size: reading again from an unaligned end is an error.
        while hasher.count() < size {
            let count = file.read(buffer)?;
            if count == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            hasher.update(&buffer[..count]);
        }
        Ok(hasher.finalize())
    }
}

#[cfg(not(windows))]
mod uncached {
    use super::*;

    pub fn is_unsupported(error: &io::Error) -> bool {
        let codes = [libc::EINVAL, libc::ENOTSUP, libc::ENOTTY];
        error.raw_os_error().is_some_and(|code| codes.contains(&code))
    }

    /// Set while writing as well as while reading: pages that are already cached
    /// would otherwise answer the read.
    #[cfg(target_os = "macos")]
    pub fn bypass_cache(file: &File) -> io::Result<()> {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor is open for the whole call.
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_NOCACHE, 1) } == -1 {
            let error = io::Error::last_os_error();
            return if is_unsupported(&error) { Ok(()) } else { Err(error) };
        }
        Ok(())
    }

    pub fn hash(path: &Path) -> io::Result<Hash> {
        let file = File::open(path)?;
        #[cfg(target_os = "macos")]
        bypass_cache(&file)?;
        Ok(Hasher::new().update_reader(file)?.finalize())
    }
}

/// Renames within one drive. Fails if `to` exists, unlike `fs::rename`.
fn rename_exclusive(from: &Path, to: &Path) -> Result<(), FileError> {
    os_rename_exclusive(from, to).map_err(|error| match error.kind() {
        io::ErrorKind::AlreadyExists => FileError::NameTaken(to.to_path_buf()),
        _ => while_doing("move", from)(error),
    })?;
    #[cfg(unix)]
    if let Some(folder) = to.parent() {
        // Makes the new name survive a power cut. Not every drive supports it.
        let _ = File::open(folder).and_then(|folder| folder.sync_all());
    }
    Ok(())
}

#[cfg(windows)]
fn os_rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};

    let wide = |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain([0]).collect() };
    // Without MOVEFILE_REPLACE_EXISTING or MOVEFILE_COPY_ALLOWED, Windows
    // refuses both to overwrite and to cross drives.
    // SAFETY: both strings end in a zero and outlive the call.
    let ok = unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), MOVEFILE_WRITE_THROUGH) };
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(target_os = "macos")]
fn os_rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let c_path = |path: &Path| CString::new(path.as_os_str().as_bytes());
    let (c_from, c_to) = (c_path(from)?, c_path(to)?);
    // SAFETY: both strings end in a zero and outlive the call.
    if unsafe { libc::renamex_np(c_from.as_ptr(), c_to.as_ptr(), libc::RENAME_EXCL) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    // exFAT and FAT, common on external drives, lack this call.
    if error.raw_os_error() == Some(libc::ENOTSUP) {
        rename_onto_reservation(from, to)
    } else {
        Err(error)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn os_rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    rename_onto_reservation(from, to)
}

/// Claims the name with an empty file, which only succeeds if it is free, and
/// then renames over that empty file. A note beside it tells our own leftover
/// from someone else's empty file, if we are stopped in between.
#[cfg(any(not(windows), test))]
fn rename_onto_reservation(from: &Path, to: &Path) -> io::Result<()> {
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let note = to.with_file_name(format!(".kestrel-reserving-{name}"));
    let is_leftover = note.exists()
        && fs::symlink_metadata(to).is_ok_and(|found| found.is_file() && found.len() == 0);
    if !is_leftover {
        OpenOptions::new().write(true).create(true).truncate(false).open(&note)?.sync_all()?;
        if let Err(error) = OpenOptions::new().write(true).create_new(true).open(to) {
            let _ = fs::remove_file(&note);
            return Err(error);
        }
    }
    let result = fs::rename(from, to);
    if result.is_err() {
        // Ours, and still empty. Leaving it would block the next attempt.
        let _ = fs::remove_file(to);
    }
    let _ = fs::remove_file(&note);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use tempfile::{TempDir, tempdir};

    thread_local! {
        static DAMAGE_WRITES: Cell<bool> = const { Cell::new(false) };
    }

    /// Plays a drive that did not store what it was given.
    pub(super) fn damage_if_asked(written: &Path) {
        if DAMAGE_WRITES.get() {
            fs::write(written, b"damaged").unwrap();
        }
    }

    fn folder_with(files: &[(&str, &[u8])]) -> TempDir {
        let folder = tempdir().unwrap();
        for (name, content) in files {
            fs::write(folder.path().join(name), content).unwrap();
        }
        folder
    }

    fn copy(folder: &TempDir, from: &str, to: &str) -> Result<Hash, FileError> {
        let source = folder.path().join(from);
        let stamp = Stamp::read(&source)?;
        copy_verified(&source, stamp, &folder.path().join(to), &folder.path().join("partial"))
    }

    #[test]
    fn copies_every_byte_and_the_modified_time() {
        // Sizes around the chunk and sector boundaries of the uncached reader.
        for size in [0, 1, 4095, 4096, 4097, CHUNK - 1, CHUNK, CHUNK + 1, 3 * CHUNK + 77] {
            let content: Vec<u8> = (0..size).map(|i| (i * 31 % 251) as u8).collect();
            let folder = folder_with(&[("a", &content)]);
            let source = folder.path().join("a");
            let old = UNIX_EPOCH + std::time::Duration::from_secs(86_400);
            let file = OpenOptions::new().write(true).open(&source).unwrap();
            file.set_modified(old).unwrap();
            drop(file);

            let hash = copy(&folder, "a", "b").unwrap();

            let copied = folder.path().join("b");
            assert_eq!(fs::read(&copied).unwrap(), content);
            assert_eq!(hash, blake3::hash(&content));
            assert_eq!(uncached::hash(&copied).unwrap(), hash, "uncached read of {size} bytes");
            assert_eq!(Stamp::read(&copied).unwrap(), Stamp::read(&source).unwrap());
            assert!(!folder.path().join("partial").exists());
        }
    }

    #[test]
    fn copy_never_replaces_a_different_file() {
        let folder = folder_with(&[("a", b"new"), ("b", b"old")]);
        assert!(matches!(copy(&folder, "a", "b"), Err(FileError::NameTaken(_))));
        assert_eq!(fs::read(folder.path().join("b")).unwrap(), b"old");
    }

    #[test]
    fn copy_accepts_an_identical_file_and_clears_its_own_leftover() {
        let folder = folder_with(&[("a", b"same"), ("b", b"same"), ("partial", b"sa")]);
        assert_eq!(copy(&folder, "a", "b").unwrap(), blake3::hash(b"same"));
        assert_eq!(copy(&folder, "a", "c").unwrap(), blake3::hash(b"same"));
    }

    #[test]
    fn a_source_edited_since_the_scan_is_not_copied() {
        let folder = folder_with(&[("a", b"before")]);
        let source = folder.path().join("a");
        let stamp = Stamp::read(&source).unwrap();
        fs::write(&source, b"after!!").unwrap();

        let result =
            copy_verified(&source, stamp, &folder.path().join("b"), &folder.path().join("partial"));

        assert!(matches!(result, Err(FileError::Changed(_))));
        assert!(!folder.path().join("b").exists());
        assert!(matches!(
            set_aside(&source, stamp, &folder.path().join("aside")),
            Err(FileError::Changed(_))
        ));
        assert_eq!(fs::read(&source).unwrap(), b"after!!");
    }

    #[test]
    fn rename_never_replaces() {
        let folder = folder_with(&[("a", b"one"), ("b", b"two")]);
        let (a, b) = (folder.path().join("a"), folder.path().join("b"));
        assert!(matches!(rename_exclusive(&a, &b), Err(FileError::NameTaken(_))));
        assert_eq!(fs::read(&a).unwrap(), b"one");
        assert_eq!(fs::read(&b).unwrap(), b"two");
    }

    #[test]
    fn reservation_rename_moves_once_and_never_replaces() {
        let folder = folder_with(&[("a", b"one"), ("b", b"two"), ("empty", b"")]);
        let path = |name: &str| folder.path().join(name);
        for taken in ["b", "empty"] {
            let before = fs::read(path(taken)).unwrap();
            assert!(rename_onto_reservation(&path("a"), &path(taken)).is_err());
            assert_eq!(fs::read(path(taken)).unwrap(), before);
        }
        rename_onto_reservation(&path("a"), &path("c")).unwrap();
        assert_eq!(fs::read(path("c")).unwrap(), b"one");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 3, "no notes left behind");
    }

    #[test]
    fn a_reservation_interrupted_by_a_crash_can_be_repeated() {
        let folder = folder_with(&[("a", b"one"), ("c", b""), (".kestrel-reserving-c", b"")]);
        let path = |name: &str| folder.path().join(name);
        rename_onto_reservation(&path("a"), &path("c")).unwrap();
        assert_eq!(fs::read(path("c")).unwrap(), b"one");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_copy_the_drive_did_not_store_is_thrown_away() {
        let folder = folder_with(&[("a", b"photo")]);
        DAMAGE_WRITES.set(true);
        let result = copy(&folder, "a", "b");
        DAMAGE_WRITES.set(false);
        assert!(matches!(result, Err(FileError::CopyMismatch(_))));
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_drive_error_is_not_mistaken_for_a_missing_feature() {
        #[cfg(windows)]
        let (failing, unsupported) = ([23, 1117], 87); // CRC error, device error
        #[cfg(not(windows))]
        let (failing, unsupported) = ([libc::EIO, libc::ENXIO], libc::ENOTSUP);
        for code in failing {
            assert!(!uncached::is_unsupported(&io::Error::from_raw_os_error(code)));
        }
        assert!(uncached::is_unsupported(&io::Error::from_raw_os_error(unsupported)));
    }

    #[test]
    fn a_copy_that_is_a_link_to_the_original_is_not_a_copy() {
        let folder = folder_with(&[("a", b"photo")]);
        let path = |name: &str| folder.path().join(name);
        fs::hard_link(path("a"), path("link")).unwrap();
        assert!(matches!(copy(&folder, "a", "link"), Err(FileError::NameTaken(_))));
        let result = delete_original(&path("a"), &path("link"), blake3::hash(b"photo"));
        assert!(matches!(result, Err(FileError::NotSafeToDelete(_))));
        assert!(path("a").exists());
    }

    #[test]
    fn an_identical_copy_does_not_excuse_a_changed_source() {
        let folder = folder_with(&[("a", b"same"), ("b", b"same")]);
        let path = |name: &str| folder.path().join(name);
        let old = Stamp { modified_ns: 1, ..Stamp::read(&path("a")).unwrap() };
        let result = copy_verified(&path("a"), old, &path("b"), &path("partial"));
        assert!(matches!(result, Err(FileError::Changed(_))));
    }

    #[test]
    fn deletes_only_when_both_files_still_match() {
        let good = blake3::hash(b"photo");
        for (aside, kept) in [("photo", "phot0"), ("phot0", "photo")] {
            let folder = folder_with(&[("aside", aside.as_bytes()), ("copy", kept.as_bytes())]);
            let path = folder.path().join("aside");
            assert!(delete_original(&path, &folder.path().join("copy"), good).is_err());
            assert!(path.exists());
        }
        let folder = folder_with(&[("aside", b"photo")]);
        let path = folder.path().join("aside");
        assert!(delete_original(&path, &folder.path().join("missing"), good).is_err());
        assert!(path.exists());
    }

    #[test]
    fn only_empty_folders_are_removed() {
        let folder = tempdir().unwrap();
        fs::create_dir_all(folder.path().join("top/empty/deeper")).unwrap();
        fs::create_dir_all(folder.path().join("top/full")).unwrap();
        fs::write(folder.path().join("top/full/a.jpg"), b"photo").unwrap();

        remove_empty_folders(&folder.path().join("top"));

        assert!(!folder.path().join("top/empty").exists());
        assert!(folder.path().join("top/full/a.jpg").exists());
    }
}

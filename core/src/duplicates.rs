//! Finds files that are byte-for-byte the same, and picks the one to keep.

use std::collections::{BTreeMap, HashMap};

use blake3::Hash;
use serde::Serialize;
use ts_rs::TS;

use crate::files;
use crate::folders::is_generic;
use crate::progress::{Monitor, Phase};
use crate::relpath::RelPath;
use crate::scan::{FoundFile, Scan};
use crate::workers;

#[derive(Debug, Clone, Default, Serialize, TS)]
#[ts(export)]
pub struct Duplicates {
    pub sets: Vec<DuplicateSet>,
    pub extra_files: usize,
    pub extra_bytes: u64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct DuplicateSet {
    pub kept: RelPath,
    pub extras: Vec<RelPath>,
}

impl Duplicates {
    /// Every extra copy with the file that is kept in its place.
    pub fn kept_by_extra(&self) -> HashMap<&RelPath, &RelPath> {
        self.sets
            .iter()
            .flat_map(|set| set.extras.iter().map(move |extra| (extra, &set.kept)))
            .collect()
    }
}

/// `None` when cancelled.
pub fn find(scan: &Scan, monitor: &Monitor) -> Option<Duplicates> {
    let mut by_size: HashMap<u64, Vec<&FoundFile>> = HashMap::new();
    for file in &scan.files {
        by_size.entry(file.stamp.size).or_default().push(file);
    }
    // Only files of equal size can be equal. Empty files say nothing.
    let candidates: Vec<&FoundFile> = by_size
        .into_iter()
        .filter(|(size, files)| *size > 0 && files.len() > 1)
        .flat_map(|(_, files)| files)
        .collect();
    let hashes = workers::map(
        &candidates,
        Phase::ComparingFiles,
        monitor,
        || (),
        // A file that can't be read is never called a duplicate.
        |(), file| files::hash_from_disk(&file.path.on_disk(&scan.root)).ok(),
    )?;

    let hash_of: HashMap<&RelPath, Hash> = candidates
        .into_iter()
        .zip(hashes)
        .filter_map(|(file, hash)| Some((&file.path, hash?)))
        .collect();
    Some(collect(scan, &hash_of))
}

/// Compares whole groups, so a photo is never kept in one place and its edits
/// in another: a group is extra only if one better placed group holds all of it.
fn collect(scan: &Scan, hash_of: &HashMap<&RelPath, Hash>) -> Duplicates {
    let mut groups: HashMap<(RelPath, String), Vec<&FoundFile>> = HashMap::new();
    for file in &scan.files {
        groups.entry(file.group()).or_default().push(file);
    }
    let mut groups: Vec<Vec<&FoundFile>> = groups.into_values().collect();
    groups.sort_by_cached_key(|files| files.iter().map(|file| preference(file)).min());

    let mut kept_with: HashMap<Hash, Vec<HashMap<Hash, &FoundFile>>> = HashMap::new();
    let mut extras_of: BTreeMap<&RelPath, Vec<&FoundFile>> = BTreeMap::new();
    for files in groups {
        let hashes: Option<Vec<Hash>> =
            files.iter().map(|file| hash_of.get(&file.path).copied()).collect();
        let home = hashes.as_ref().and_then(|hashes| {
            let homes = kept_with.get(&hashes[0])?;
            homes.iter().find(|kept| hashes.iter().all(|hash| kept.contains_key(hash)))
        });
        if let (Some(hashes), Some(home)) = (&hashes, home) {
            for (file, hash) in files.iter().zip(hashes) {
                extras_of.entry(&home[hash].path).or_default().push(file);
            }
            continue;
        }
        let content: HashMap<Hash, &FoundFile> =
            files.iter().filter_map(|file| Some((*hash_of.get(&file.path)?, *file))).collect();
        for hash in content.keys() {
            kept_with.entry(*hash).or_default().push(content.clone());
        }
    }

    let extras = extras_of.values().flatten();
    Duplicates {
        extra_files: extras.clone().count(),
        extra_bytes: extras.map(|file| file.stamp.size).sum(),
        sets: extras_of
            .into_iter()
            .map(|(kept, extras)| DuplicateSet {
                kept: kept.clone(),
                extras: extras.into_iter().map(|file| file.path.clone()).collect(),
            })
            .collect(),
    }
}

/// The lowest is kept: the file whose folder says the most about it.
fn preference(file: &FoundFile) -> (bool, usize, bool, i64, usize, RelPath) {
    let path = &file.path;
    let folder = path.parent();
    let spare = |name: &str| {
        let name = name.to_lowercase();
        ["backup", "copy", "kopi", "usb"].iter().any(|word| name.contains(word))
    };
    let vague = folder.parts().filter(|part| is_generic(part)).count();
    (
        folder.parts().any(spare),
        if folder == RelPath::root() { 1 } else { vague },
        spare(path.file_name()),
        // The oldest date is the likeliest to be the real one.
        file.stamp.modified_ns,
        path.as_str().len(),
        path.clone(),
    )
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::AtomicBool;

    fn sets(files: &[(&str, &str)]) -> Vec<(String, Vec<String>)> {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        for (name, content) in files {
            fs::create_dir_all(root.join(name).parent().unwrap()).unwrap();
            fs::write(root.join(name), content).unwrap();
        }
        let cancelled = AtomicBool::new(false);
        let monitor = Monitor { report: &|_| {}, cancelled: &cancelled };
        let scan = crate::scan::scan(&root, &monitor).unwrap().unwrap();
        let text = |path: &RelPath| path.as_str().to_owned();
        find(&scan, &monitor)
            .unwrap()
            .sets
            .iter()
            .map(|set| (text(&set.kept), set.extras.iter().map(text).collect()))
            .collect()
    }

    #[test]
    fn keeps_the_copy_in_the_most_telling_folder() {
        let found = sets(&[
            ("a.jpg", "cake"),
            ("Backup 2012/Grandma's 80th/a.jpg", "cake"),
            ("DCIM/a.jpg", "cake"),
            ("Grandma's 80th/a.jpg", "cake"),
            ("other/same size.jpg", "coke"),
        ]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "Grandma's 80th/a.jpg");
        assert_eq!(found[0].1.len(), 3);
    }

    #[test]
    fn a_copy_with_its_own_edits_is_not_extra() {
        let photo_only = [("Mum/a.jpg", "photo"), ("Zoo/a.jpg", "photo")];
        assert_eq!(sets(&photo_only).len(), 1);
        let edited = [("Mum/a.jpg", "photo"), ("Zoo/a.jpg", "photo"), ("Zoo/a.xmp", "edits")];
        assert!(sets(&edited).is_empty());
        let whole_copy = [
            ("Mum/a.jpg", "photo"),
            ("Mum/a.xmp", "edits"),
            ("Zoo/a.jpg", "photo"),
            ("Zoo/a.xmp", "edits"),
        ];
        assert_eq!(sets(&whole_copy).len(), 2);
    }

    #[test]
    fn edits_that_match_another_photos_edits_stay_with_their_photo() {
        // Edit files are often the same for many photos.
        let found = sets(&[
            ("Mum/a.jpg", "photo"),
            ("Zoo/a.jpg", "photo"),
            ("Zoo/a.aae", "crop"),
            ("Ann/q.jpg", "other photo"),
            ("Ann/q.aae", "crop"),
        ]);
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn empty_files_are_not_duplicates() {
        assert!(sets(&[("a.jpg", ""), ("b.jpg", "")]).is_empty());
    }
}

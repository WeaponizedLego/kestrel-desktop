//! Decides the exact destination of every file. Reads disk, changes nothing.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde::Deserialize;
use ts_rs::TS;
use unicode_normalization::UnicodeNormalization;

use crate::duplicates::Duplicates;
use crate::files::{self, FileError, Stamp};
use crate::folders::Placement;
use crate::jobs::Mode;
use crate::progress::{Monitor, Phase};
use crate::relpath::{FolderNameError, RelPath};
use crate::scan::{FoundFile, Kind, OffLimits, Scan, ensure_allowed};

pub const UNKNOWN_DATE_FOLDER: &str = "Unknown date";

#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    #[error(transparent)]
    OffLimits(#[from] OffLimits),
    #[error(
        "The new folder can't be inside the old one, or the other way round. Choose a separate folder."
    )]
    Overlap,
    #[error(transparent)]
    FolderName(#[from] FolderNameError),
    #[error(transparent)]
    File(#[from] FileError),
    #[error("Cancelled.")]
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct PlannedFile {
    pub source: RelPath,
    pub destination: RelPath,
    pub stamp: Stamp,
}

/// Everything the user decided on the way here.
#[derive(Debug, Default, Deserialize, TS)]
#[ts(export)]
pub struct Choices {
    /// Folders not listed keep their name.
    #[ts(as = "HashMap<String, Placement>")]
    pub placements: HashMap<RelPath, Placement>,
    pub keep_extra_copies: bool,
    /// Similar photos the user does not want. They stay where they are.
    pub left_out: HashSet<RelPath>,
}

/// What a set of choices means for the scanned files.
pub struct Selection<'a> {
    pub files: Vec<&'a FoundFile>,
    /// Exact copies, each with the file that takes its place.
    extras: Vec<(&'a FoundFile, &'a RelPath)>,
}

impl<'a> Selection<'a> {
    pub fn new(scan: &'a Scan, duplicates: &'a Duplicates, choices: &Choices) -> Self {
        let kept_by_extra = duplicates.kept_by_extra();
        let mut selection = Self { files: Vec::new(), extras: Vec::new() };
        let mut left_out = Vec::new();
        for file in &scan.files {
            let kept = kept_by_extra.get(&file.path).copied();
            if choices.left_out.contains(kept.unwrap_or(&file.path)) {
                left_out.push(file.group());
            } else if let Some(kept) = kept.filter(|_| !choices.keep_extra_copies) {
                selection.extras.push((file, kept));
            } else {
                selection.files.push(file);
            }
        }
        selection.leave_companions_with(left_out.into_iter().collect());
        selection
    }

    /// Edits stay beside a photo that was left out, unless they also belong to
    /// one that was not.
    fn leave_companions_with(&mut self, left_out: HashSet<(RelPath, String)>) {
        if left_out.is_empty() {
            return;
        }
        let still_here: HashSet<_> = self
            .files
            .iter()
            .filter(|file| file.kind != Kind::Companion)
            .map(|file| file.group())
            .collect();
        self.files.retain(|file| {
            let group = file.group();
            !left_out.contains(&group) || still_here.contains(&group)
        });
    }
}

/// `destination` must be canonical.
pub fn plan(
    scan: &Scan,
    selection: &Selection,
    choices: &Choices,
    mode: Mode,
    destination: &Path,
    monitor: &Monitor,
) -> Result<Vec<PlannedFile>, PlanError> {
    ensure_allowed(destination)?;
    if destination.starts_with(&scan.root) || scan.root.starts_with(destination) {
        return Err(PlanError::Overlap);
    }
    let mut names = Names { scan, destination, used: HashSet::new() };
    let mut planned = Vec::with_capacity(scan.files.len());
    for group in groups(&selection.files) {
        if monitor.is_cancelled() {
            return Err(PlanError::Cancelled);
        }
        let folder = folder_for(&group, &choices.placements)?;
        planned.extend(names.assign(&group, &folder)?);
        monitor.report(Phase::Planning, planned.len(), Some(selection.files.len()));
    }
    if mode == Mode::Move {
        planned.extend(plan_extras(&selection.extras, &planned));
    }
    Ok(planned)
}

/// An extra copy shares the destination of the file that is kept. `jobs` then
/// proves they are identical before setting the extra aside, and again before
/// deleting it.
fn plan_extras(extras: &[(&FoundFile, &RelPath)], planned: &[PlannedFile]) -> Vec<PlannedFile> {
    let destinations: HashMap<&RelPath, &RelPath> =
        planned.iter().map(|file| (&file.source, &file.destination)).collect();
    extras
        .iter()
        .filter_map(|(file, kept)| {
            Some(PlannedFile {
                source: file.path.clone(),
                destination: (*destinations.get(kept)?).clone(),
                stamp: file.stamp,
            })
        })
        .collect()
}

struct Group<'a> {
    stem: &'a str,
    files: Vec<&'a FoundFile>,
}

fn groups<'a>(files: &[&'a FoundFile]) -> Vec<Group<'a>> {
    let mut groups: BTreeMap<((RelPath, String), usize), Group> = BTreeMap::new();
    let mut names = HashSet::new();
    for file in files {
        // On some drives `a.jpg` and `A.jpg` are two files, but they can't both
        // keep that name everywhere, so they become two groups.
        let mut twin = 0;
        while !names.insert((key(&file.path), twin)) {
            twin += 1;
        }
        groups
            .entry((file.group(), twin))
            .or_insert_with(|| Group { stem: file.stem(), files: Vec::new() })
            .files
            .push(file);
    }
    groups.into_values().collect()
}

fn folder_for(
    group: &Group,
    placements: &HashMap<RelPath, Placement>,
) -> Result<RelPath, FolderNameError> {
    let source = group.files[0].path.parent();
    match placements.get(&source).unwrap_or(&Placement::Keep) {
        Placement::Keep => Ok(source),
        Placement::Named { folder } => RelPath::from_user(folder),
        Placement::ByMonth => {
            let taken = group.files.iter().filter_map(|file| file.taken).min();
            RelPath::from_user(&match taken {
                Some(taken) => taken.format("%Y/%Y-%m").to_string(),
                None => UNKNOWN_DATE_FOLDER.to_owned(),
            })
        }
    }
}

struct Names<'a> {
    scan: &'a Scan,
    destination: &'a Path,
    used: HashSet<String>,
}

impl Names<'_> {
    /// Gives a whole group free names, adding " (2)" and so on when needed.
    fn assign(&mut self, group: &Group, folder: &RelPath) -> Result<Vec<PlannedFile>, FileError> {
        let mut number = 1;
        loop {
            let planned: Vec<PlannedFile> = group
                .files
                .iter()
                .map(|file| PlannedFile {
                    source: file.path.clone(),
                    destination: folder.join(&numbered(file.path.file_name(), group.stem, number)),
                    stamp: file.stamp,
                })
                .collect();
            if self.all_free(&planned)? {
                self.used.extend(planned.iter().map(|file| key(&file.destination)));
                return Ok(planned);
            }
            number += 1;
        }
    }

    fn all_free(&self, planned: &[PlannedFile]) -> Result<bool, FileError> {
        for file in planned {
            if self.used.contains(&key(&file.destination)) || !self.free_on_disk(file)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// A name is also free when it already holds this very photo, so organising
    /// the same folder twice does not make a second copy. With another modified
    /// time it is kept beside it: that can be the only date a photo has.
    fn free_on_disk(&self, file: &PlannedFile) -> Result<bool, FileError> {
        let target = file.destination.on_disk(self.destination);
        if !files::exists(&target)? {
            return Ok(true);
        }
        let found = Stamp::read(&target)?;
        let is_file = target.is_file() && !target.is_symlink();
        if !is_file || found.size != file.stamp.size || !same_time(found, file.stamp) {
            return Ok(false);
        }
        let source = file.source.on_disk(&self.scan.root);
        Ok(files::hash_from_disk(&target)? == files::hash_from_disk(&source)?)
    }
}

/// FAT drives only store even seconds.
fn same_time(a: Stamp, b: Stamp) -> bool {
    a.modified_ns.abs_diff(b.modified_ns) <= 2_000_000_000
}

/// Equal for names that Windows or macOS would treat as one, such as `A.jpg` and
/// `a.jpg`, or two ways of writing `å`.
fn key(path: &RelPath) -> String {
    path.as_str().nfc().collect::<String>().to_lowercase()
}

/// `IMG_1.jpg.xmp` becomes `IMG_1 (2).jpg.xmp`.
fn numbered(name: &str, stem: &str, number: usize) -> String {
    match name.get(stem.len()..) {
        Some(ending) if number > 1 => format!("{} ({number}){ending}", &name[..stem.len()]),
        _ => name.to_owned(),
    }
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::AtomicBool;

    fn plan_of(
        sources: &[(&str, &str)],
        existing: &[(&str, &str)],
        placements: &[(&str, Placement)],
    ) -> Vec<(String, String)> {
        let placements = placements
            .iter()
            .map(|(path, placement)| (RelPath::from_user(path).unwrap(), placement.clone()))
            .collect();
        let choices = Choices { placements, keep_extra_copies: true, ..Choices::default() };
        plan_with(sources, existing, &choices, Mode::Move)
    }

    fn plan_with(
        sources: &[(&str, &str)],
        existing: &[(&str, &str)],
        choices: &Choices,
        mode: Mode,
    ) -> Vec<(String, String)> {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let (from, to) = (root.join("from"), root.join("to"));
        for (base, files) in [(&from, sources), (&to, existing)] {
            fs::create_dir_all(base).unwrap();
            for (name, content) in files {
                fs::create_dir_all(base.join(name).parent().unwrap()).unwrap();
                fs::write(base.join(name), content).unwrap();
            }
        }
        let cancelled = AtomicBool::new(false);
        let monitor = Monitor { report: &|_| {}, cancelled: &cancelled };
        let scan = crate::scan::scan(&from, &monitor).unwrap().unwrap();
        let duplicates = crate::duplicates::find(&scan, &monitor).unwrap();
        let selection = Selection::new(&scan, &duplicates, choices);
        plan(&scan, &selection, choices, mode, &to, &monitor)
            .unwrap()
            .into_iter()
            .map(|file| (file.source.as_str().to_owned(), file.destination.as_str().to_owned()))
            .collect()
    }

    fn destinations(planned: &[(String, String)]) -> Vec<&str> {
        planned.iter().map(|(_, destination)| destination.as_str()).collect()
    }

    fn named(folder: &str) -> Placement {
        Placement::Named { folder: folder.to_owned() }
    }

    #[test]
    fn merged_folders_keep_every_photo_and_keep_groups_together() {
        let planned = plan_of(
            &[
                ("a/IMG_1.jpg", "one"),
                ("b/img_1.JPG", "two"),
                ("b/img_1.JPG.xmp", "edits"),
                ("b/img_1.mov", "live"),
            ],
            &[],
            &[("a", named("All")), ("b", named("All"))],
        );
        assert_eq!(
            destinations(&planned),
            ["All/IMG_1.jpg", "All/img_1 (2).JPG", "All/img_1 (2).JPG.xmp", "All/img_1 (2).mov",]
        );
    }

    #[test]
    fn identical_photos_from_two_folders_both_survive() {
        let planned = plan_of(
            &[("a/x.jpg", "same"), ("b/x.jpg", "same")],
            &[],
            &[("a", named("All")), ("b", named("All"))],
        );
        assert_eq!(destinations(&planned), ["All/x.jpg", "All/x (2).jpg"]);
    }

    #[test]
    fn existing_files_are_reused_only_when_identical() {
        let planned = plan_of(
            &[("a/same.jpg", "photo"), ("a/other.jpg", "photo"), ("a/short.jpg", "photo")],
            &[("a/same.jpg", "photo"), ("a/other.jpg", "phot0"), ("a/short.jpg", "p")],
            &[],
        );
        assert_eq!(destinations(&planned), ["a/other (2).jpg", "a/same.jpg", "a/short (2).jpg"]);
    }

    #[test]
    fn by_month_never_guesses() {
        let planned = plan_of(
            &[("a/IMG_20040712.jpg", "1"), ("a/IMG_20040712.xmp", "2"), ("a/beach.jpg", "3")],
            &[],
            &[("a", Placement::ByMonth)],
        );
        assert_eq!(
            destinations(&planned),
            [
                "Unknown date/beach.jpg",
                "2004/2004-07/IMG_20040712.jpg",
                "2004/2004-07/IMG_20040712.xmp",
            ]
        );
    }

    #[test]
    fn extra_copies_share_a_destination_on_move_and_are_skipped_on_copy() {
        let sources = [("Backup/x.jpg", "same"), ("Mum/x.jpg", "same"), ("Mum/y.jpg", "other")];
        let choices = Choices::default();
        let moved = plan_with(&sources, &[], &choices, Mode::Move);
        assert_eq!(destinations(&moved), ["Mum/x.jpg", "Mum/y.jpg", "Mum/x.jpg"]);
        assert_eq!(moved[2].0, "Backup/x.jpg");
        let copied = plan_with(&sources, &[], &choices, Mode::Copy);
        assert_eq!(destinations(&copied), ["Mum/x.jpg", "Mum/y.jpg"]);
    }

    #[test]
    fn a_photo_left_out_is_not_planned_and_neither_are_its_copies_or_edits() {
        let sources = [
            ("Backup/x.jpg", "same"),
            ("Mum/x.jpg", "same"),
            ("Mum/y.jpg", "other"),
            ("Mum/y.xmp", "edits"),
            ("Mum/z.jpg", "keep me"),
        ];
        let left_out =
            ["Mum/x.jpg", "Mum/y.jpg"].map(|path| RelPath::from_user(path).unwrap()).into();
        for keep_extra_copies in [true, false] {
            let choices = Choices {
                left_out: HashSet::clone(&left_out),
                keep_extra_copies,
                ..Choices::default()
            };
            assert_eq!(
                destinations(&plan_with(&sources, &[], &choices, Mode::Move)),
                ["Mum/z.jpg"]
            );
        }
    }

    #[test]
    fn overlapping_folders_are_refused() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let cancelled = AtomicBool::new(false);
        let monitor = Monitor { report: &|_| {}, cancelled: &cancelled };
        for (from, to) in [("x", "x/y"), ("x/y", "x"), ("x", "x")] {
            let scan = Scan { root: root.join(from), files: Vec::new(), left_alone: Vec::new() };
            let (duplicates, choices) = (Duplicates::default(), Choices::default());
            let selection = Selection::new(&scan, &duplicates, &choices);
            let result = plan(&scan, &selection, &choices, Mode::Copy, &root.join(to), &monitor);
            assert!(matches!(result, Err(PlanError::Overlap)));
        }
    }
}

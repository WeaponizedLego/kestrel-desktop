//! These tests are the promise in `docs/safety.md`. Do not weaken them.
#![allow(clippy::disallowed_methods)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use proptest::prelude::*;
use tempfile::TempDir;

use super::*;
use crate::folders::Placement;
use crate::plan::{Choices, Selection};
use crate::{duplicates, plan, scan};

struct World {
    _folder: TempDir,
    from: PathBuf,
    to: PathBuf,
    jobs: Jobs,
}

impl World {
    fn new(files: &[(&str, &str)]) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let (from, to) = (root.join("from"), root.join("to"));
        fs::create_dir_all(&from).unwrap();
        fs::create_dir_all(&to).unwrap();
        for (name, content) in files {
            fs::create_dir_all(from.join(name).parent().unwrap()).unwrap();
            fs::write(from.join(name), content).unwrap();
        }
        Self { jobs: Jobs::open(&root.join("jobs.db")).unwrap(), _folder: folder, from, to }
    }

    fn job(&mut self, mode: Mode, placements: &HashMap<RelPath, Placement>) -> i64 {
        let choices = Choices {
            placements: placements.clone(),
            keep_extra_copies: true,
            ..Choices::default()
        };
        self.job_with(mode, &choices)
    }

    fn job_with(&mut self, mode: Mode, choices: &Choices) -> i64 {
        let planned = with_monitor(usize::MAX, |monitor| {
            let scan = scan::scan(&self.from, monitor).unwrap().unwrap();
            let duplicates = duplicates::find(&scan, monitor).unwrap();
            let selection = Selection::new(&scan, &duplicates, choices);
            plan::plan(&scan, &selection, choices, mode, &self.to, monitor).unwrap()
        });
        self.jobs.create(mode, &self.from, &self.to, &planned).unwrap()
    }

    fn run(&mut self, job: i64) {
        with_monitor(usize::MAX, |monitor| self.jobs.run(job, monitor)).unwrap();
    }

    fn delete(&mut self, job: i64) {
        with_monitor(usize::MAX, |monitor| self.jobs.delete_originals(job, monitor)).unwrap();
    }

    fn restore(&mut self, job: i64) {
        with_monitor(usize::MAX, |monitor| self.jobs.restore_originals(job, monitor)).unwrap();
    }

    fn summary(&self) -> JobSummary {
        self.jobs.list().unwrap().remove(0)
    }

    /// As if the program died after touching the files but before recording it.
    fn forget_last_step(&self, stage: Stage) {
        self.jobs.db.execute("UPDATE file SET stage = ?1", [stage.as_str()]).unwrap();
        // Emptied folders are cleared only after every step is recorded.
        fs::create_dir_all(self.jobs.job(1).unwrap().aside_root()).unwrap();
    }

    fn set_aside_file(&self, name: &str) -> PathBuf {
        let job = self.jobs.job(1).unwrap();
        job.aside_root().join(name)
    }
}

/// Runs `work`, cancelling after `reports` progress reports.
fn with_monitor<T>(reports: usize, work: impl FnOnce(&Monitor) -> T) -> T {
    let cancelled = AtomicBool::new(reports == 0);
    let seen = AtomicUsize::new(0);
    let report = |_| {
        if seen.fetch_add(1, Ordering::Relaxed) + 1 >= reports {
            cancelled.store(true, Ordering::Relaxed);
        }
    };
    work(&Monitor { report: &report, cancelled: &cancelled })
}

/// Every file under `root` with its content.
fn tree(root: &Path) -> BTreeMap<String, String> {
    walkdir::WalkDir::new(root)
        .into_iter()
        .map(Result::unwrap)
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| {
            let name = RelPath::from_disk(root, entry.path()).unwrap();
            (name.as_str().to_owned(), fs::read_to_string(entry.path()).unwrap())
        })
        .collect()
}

fn owned(files: &[(&str, &str)]) -> BTreeMap<String, String> {
    files.iter().map(|(name, content)| ((*name).to_owned(), (*content).to_owned())).collect()
}

const PHOTOS: &[(&str, &str)] = &[("Mum/a.jpg", "one"), ("Mum/b.jpg", "two"), ("c.jpg", "three")];

#[test]
fn copy_leaves_the_source_exactly_as_it_was() {
    let mut world = World::new(PHOTOS);
    let job = world.job(Mode::Copy, &HashMap::new());
    world.run(job);
    world.delete(job);

    assert_eq!(tree(&world.from), owned(PHOTOS));
    assert_eq!(tree(&world.to), owned(PHOTOS));
    let summary = world.summary();
    assert_eq!((summary.unfinished, summary.set_aside, summary.failed), (0, 0, 0));
}

#[test]
fn move_deletes_only_after_the_separate_confirmation() {
    let mut world = World::new(PHOTOS);
    let job = world.job(Mode::Move, &HashMap::new());
    world.run(job);

    assert_eq!(tree(&world.to), owned(PHOTOS));
    assert_eq!(tree(&world.from).len(), 3, "originals are still on the drive");
    assert_eq!(fs::read_to_string(world.set_aside_file("Mum/a.jpg")).unwrap(), "one");
    assert_eq!(world.summary().set_aside_bytes, 11);

    world.delete(job);
    assert_eq!(tree(&world.from), BTreeMap::new());
    assert!(!world.from.join(SET_ASIDE_FOLDER).exists());
    assert_eq!(tree(&world.to), owned(PHOTOS));
    assert_eq!(world.summary().deleted, 3);
}

#[test]
fn restore_puts_every_original_back() {
    let mut world = World::new(PHOTOS);
    let job = world.job(Mode::Move, &HashMap::new());
    world.run(job);
    world.restore(job);

    assert_eq!(tree(&world.from), owned(PHOTOS));
    assert_eq!(tree(&world.to), owned(PHOTOS));
    assert_eq!(world.summary().restored, 3);
    world.delete(job);
    assert_eq!(tree(&world.from), owned(PHOTOS), "nothing is left to delete");
}

#[test]
fn a_crash_before_recording_any_step_is_repaired() {
    let mut world = World::new(PHOTOS);
    let job = world.job(Mode::Move, &HashMap::new());

    world.run(job);
    world.forget_last_step(Stage::Copied);
    world.run(job);
    assert_eq!(world.summary().set_aside, 3);

    world.restore(job);
    world.forget_last_step(Stage::SetAside);
    world.restore(job);
    assert_eq!(world.summary().restored, 3);

    world.forget_last_step(Stage::Planned);
    world.run(job);
    assert_eq!(world.summary().set_aside, 3);
    assert_eq!(tree(&world.to), owned(PHOTOS), "no second copies");

    world.delete(job);
    world.forget_last_step(Stage::SetAside);
    world.delete(job);
    let summary = world.summary();
    assert_eq!((summary.deleted, summary.failed), (3, 0));
    assert_eq!(tree(&world.to), owned(PHOTOS));
}

#[test]
fn originals_survive_if_the_copy_is_lost_or_damaged() {
    let mut world = World::new(PHOTOS);
    let job = world.job(Mode::Move, &HashMap::new());
    world.run(job);
    fs::write(world.to.join("Mum/a.jpg"), "0ne").unwrap();
    fs::remove_file(world.to.join("c.jpg")).unwrap();

    world.delete(job);

    assert_eq!(fs::read_to_string(world.set_aside_file("Mum/a.jpg")).unwrap(), "one");
    assert_eq!(fs::read_to_string(world.set_aside_file("c.jpg")).unwrap(), "three");
    let summary = world.summary();
    assert_eq!((summary.deleted, summary.set_aside, summary.failed), (1, 2, 2));
}

#[test]
fn a_name_taken_after_planning_is_not_replaced() {
    let mut world = World::new(PHOTOS);
    let job = world.job(Mode::Move, &HashMap::new());
    fs::write(world.to.join("c.jpg"), "someone else's").unwrap();
    world.run(job);

    assert_eq!(fs::read_to_string(world.to.join("c.jpg")).unwrap(), "someone else's");
    assert_eq!(fs::read_to_string(world.from.join("c.jpg")).unwrap(), "three");
    assert_eq!(world.jobs.failures(job).unwrap()[0].path.as_str(), "c.jpg");
    assert_eq!(world.summary().unfinished, 1);
}

#[test]
fn a_disconnected_drive_stops_the_job_and_blames_no_file() {
    let mut world = World::new(PHOTOS);
    let job = world.job(Mode::Move, &HashMap::new());
    let unplugged = world.to.with_extension("unplugged");
    fs::rename(&world.to, &unplugged).unwrap();

    let result = with_monitor(usize::MAX, |monitor| world.jobs.run(job, monitor));

    assert!(matches!(result, Err(JobError::Unreachable(_))));
    assert_eq!(world.summary().failed, 0);
    fs::rename(&unplugged, &world.to).unwrap();
    world.run(job);
    assert_eq!(world.summary().set_aside, 3);
}

#[test]
fn extra_copies_are_deleted_only_while_the_kept_photo_is_intact() {
    let files = &[("Backup/a.jpg", "one"), ("Mum/a.jpg", "one"), ("Mum/b.jpg", "two")];
    for damaged in [false, true] {
        let mut world = World::new(files);
        let job = world.job_with(Mode::Move, &Choices::default());
        world.run(job);
        assert_eq!(tree(&world.to), owned(&files[1..]));
        assert_eq!((world.summary().copied, world.summary().set_aside), (2, 3));

        if damaged {
            fs::write(world.to.join("Mum/a.jpg"), "0ne").unwrap();
        }
        world.delete(job);
        let left: Vec<String> = tree(&world.from).into_values().collect();
        assert_eq!(left, if damaged { vec!["one", "one"] } else { vec![] });
    }
}

#[test]
fn an_extra_copy_steps_in_when_the_kept_photo_cannot_be_copied() {
    let mut world = World::new(&[("Backup/a.jpg", "one"), ("Mum/a.jpg", "one")]);
    let job = world.job_with(Mode::Move, &Choices::default());
    fs::write(world.from.join("Mum/a.jpg"), "edited since").unwrap();
    world.run(job);

    assert_eq!(tree(&world.to), owned(&[("Mum/a.jpg", "one")]));
    assert_eq!(fs::read_to_string(world.from.join("Mum/a.jpg")).unwrap(), "edited since");
    assert_eq!(world.summary().failed, 1);
}

#[test]
fn an_original_is_not_set_aside_while_its_copy_is_missing() {
    let mut world = World::new(PHOTOS);
    let job = world.job(Mode::Move, &HashMap::new());
    world.run(job);
    world.restore(job);
    world.forget_last_step(Stage::Copied);
    fs::remove_file(world.to.join("c.jpg")).unwrap();

    world.run(job);
    assert_eq!(fs::read_to_string(world.from.join("c.jpg")).unwrap(), "three");
    assert_eq!((world.summary().set_aside, world.summary().unfinished), (2, 1));

    world.run(job);
    assert_eq!(tree(&world.to), owned(PHOTOS), "it is copied again");
    assert_eq!((world.summary().set_aside, world.summary().failed), (3, 0));
}

#[test]
fn another_drive_at_the_same_place_is_not_mistaken_for_the_originals() {
    let mut world = World::new(PHOTOS);
    let job = world.job(Mode::Move, &HashMap::new());
    world.run(job);
    let real = world.from.with_extension("real");
    fs::rename(&world.from, &real).unwrap();
    fs::create_dir_all(&world.from).unwrap();

    let deleted = with_monitor(usize::MAX, |monitor| world.jobs.delete_originals(job, monitor));
    let restored = with_monitor(usize::MAX, |monitor| world.jobs.restore_originals(job, monitor));
    assert!(matches!(deleted, Err(JobError::AsideMissing(_))));
    assert!(matches!(restored, Err(JobError::AsideMissing(_))));

    fs::remove_dir(&world.from).unwrap();
    fs::rename(&real, &world.from).unwrap();
    world.restore(job);
    assert_eq!(tree(&world.from), owned(PHOTOS));
}

#[test]
fn restore_finds_originals_whose_set_aside_was_not_recorded() {
    let mut world = World::new(PHOTOS);
    let job = world.job(Mode::Move, &HashMap::new());
    world.run(job);
    let forget = "UPDATE file SET stage = 'copied' WHERE source != 'c.jpg'";
    world.jobs.db.execute(forget, []).unwrap();
    world.restore(job);
    assert_eq!(tree(&world.from), owned(PHOTOS));
    assert_eq!(world.summary().restored, 3);
}

#[test]
fn a_new_file_in_the_old_place_does_not_block_a_repair() {
    let mut world = World::new(PHOTOS);
    let job = world.job(Mode::Move, &HashMap::new());
    world.run(job);
    world.forget_last_step(Stage::Copied);
    fs::write(world.from.join("c.jpg"), "a new photo").unwrap();
    world.run(job);
    assert_eq!((world.summary().set_aside, world.summary().failed), (3, 0));
    world.delete(job);
    assert_eq!(tree(&world.from), owned(&[("c.jpg", "a new photo")]));
}

#[test]
fn only_one_program_can_use_the_records() {
    let world = World::new(PHOTOS);
    let second = Connection::open(world.from.with_file_name("jobs.db")).unwrap();
    assert!(second.execute("DELETE FROM job", []).is_err());
}

/// The contents of each photo with everything that belongs to it.
fn groups(root: &Path) -> Vec<BTreeSet<String>> {
    let mut groups: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (name, content) in tree(root) {
        let stem = name.rsplit_once('.').unwrap().0.to_lowercase();
        groups.entry(stem).or_default().insert(content);
    }
    groups.into_values().collect()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    /// Whatever the names, contents, choices and interruptions, every photo
    /// that went in can be found afterwards, together with its edits.
    #[test]
    fn no_photo_is_ever_lost(
        files in prop::collection::btree_map("[abAB]/[xyXY]{1,2}\\.(jpg|JPG|mov|xmp)", "[01]{0,2}", 1..10),
        merge in any::<bool>(),
        keep_extra_copies in any::<bool>(),
        stops in prop::collection::vec(0usize..12, 0..4),
        ending in 0..3,
        ending_stops in prop::collection::vec(0usize..6, 0..3),
    ) {
        // Names differing only by case are one file on Windows and macOS.
        let mut unique = BTreeMap::new();
        for (name, content) in &files {
            unique.entry(name.to_lowercase()).or_insert((name.as_str(), content.as_str()));
        }
        let files: Vec<_> = unique.into_values().collect();
        let mut world = World::new(&files);
        let placements = if merge {
            ["a", "b", "A", "B"]
                .map(|name| (RelPath::from_user(name).unwrap(), Placement::Named { folder: "All".into() }))
                .into()
        } else {
            HashMap::new()
        };
        let mut before: Vec<&str> = files.iter().map(|(_, content)| *content).collect();
        before.sort_unstable();
        let groups_before = groups(&world.from);
        let contents = |root: &Path| {
            let mut contents: Vec<String> = tree(root).into_values().collect();
            contents.sort_unstable();
            contents
        };
        let all_is_in = |library: &Path| {
            let after = groups(library);
            groups_before.iter().all(|group| after.iter().any(|kept| kept.is_superset(group)))
        };

        let choices = Choices { placements, keep_extra_copies, ..Choices::default() };
        let job = world.job_with(Mode::Move, &choices);
        for reports in stops {
            with_monitor(reports, |monitor| world.jobs.run(job, monitor)).unwrap();
            prop_assert_eq!(&contents(&world.from), &before, "an original vanished mid-job");
        }
        world.run(job);
        prop_assert!(all_is_in(&world.to));
        prop_assert_eq!(&contents(&world.from), &before);
        if keep_extra_copies {
            prop_assert_eq!(&contents(&world.to), &before);
        }
        let library = tree(&world.to);

        for reports in ending_stops {
            with_monitor(reports, |monitor| match ending {
                0 => world.jobs.delete_originals(job, monitor),
                1 => world.jobs.restore_originals(job, monitor),
                _ => Ok(()),
            }).unwrap();
            prop_assert_eq!(&tree(&world.to), &library);
        }
        match ending {
            0 => world.delete(job),
            1 => world.restore(job),
            _ => {}
        }
        prop_assert_eq!(&tree(&world.to), &library);
        prop_assert_eq!(world.summary().failed, 0);
        if ending == 0 {
            prop_assert!(contents(&world.from).is_empty());
        } else {
            prop_assert_eq!(&contents(&world.from), &before);
        }
    }
}

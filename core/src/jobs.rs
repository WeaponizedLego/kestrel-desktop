//! Carries out a plan, one recorded step at a time.
//!
//! Every step can be repeated: a crash between touching a file and recording it
//! is repaired by running the job again. See `docs/safety.md`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use blake3::Hash;
use chrono::Local;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::files::{self, FileError, Stamp};
use crate::plan::PlannedFile;
use crate::progress::{CurrentFile, Monitor, Phase, Progress};
use crate::relpath::RelPath;

/// Plainly named, so it explains itself to someone who finds it on the drive.
pub const SET_ASIDE_FOLDER: &str = "Kestrel - originals waiting for your OK";

/// Room to leave on the destination drive.
const SPARE_BYTES: u64 = 512 * 1024 * 1024;

const SCHEMA_VERSION: i64 = 1;
const SCHEMA: &str = "
    CREATE TABLE job (
        id INTEGER PRIMARY KEY,
        mode TEXT NOT NULL,
        source_root TEXT NOT NULL,
        destination_root TEXT NOT NULL,
        aside_name TEXT NOT NULL,
        created_at TEXT NOT NULL
    ) STRICT;
    CREATE TABLE file (
        id INTEGER PRIMARY KEY,
        job_id INTEGER NOT NULL REFERENCES job(id),
        source TEXT NOT NULL,
        destination TEXT NOT NULL,
        size INTEGER NOT NULL,
        modified_ns INTEGER NOT NULL,
        stage TEXT NOT NULL,
        hash TEXT,
        error TEXT
    ) STRICT;
    CREATE INDEX file_by_job ON file(job_id, stage);
";

#[derive(Debug, thiserror::Error)]
pub enum JobError {
    #[error("Kestrel's own records could not be used: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("Kestrel's records were made by a newer version. Please update Kestrel.")]
    NewerDatabase,
    #[error("Kestrel's records are damaged: {0}")]
    Damaged(String),
    #[error("There is nothing to organise.")]
    Empty,
    #[error("The name of a chosen folder contains unreadable characters.")]
    UnreadableRoot,
    #[error("{} can't be reached. Is the drive connected?", files::display(.0))]
    Unreachable(PathBuf),
    #[error("The originals set aside in {} can't be found. Is the right drive connected?", files::display(.0))]
    AsideMissing(PathBuf),
    #[error("The destination drive needs {} more free space.", readable_size(*.0))]
    NotEnoughSpace(u64),
    #[error(transparent)]
    File(#[from] FileError),
}

fn readable_size(bytes: u64) -> String {
    let megabytes = bytes.div_ceil(1_000_000);
    if megabytes < 1000 {
        format!("{megabytes} MB")
    } else {
        format!("{} GB", megabytes.div_ceil(1000))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Copy,
    Move,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::Move => "move",
        }
    }

    fn parse(text: &str) -> Result<Self, JobError> {
        match text {
            "copy" => Ok(Self::Copy),
            "move" => Ok(Self::Move),
            other => Err(JobError::Damaged(format!("unknown mode {other}"))),
        }
    }
}

/// How far one file has come. The table in `docs/safety.md` describes each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Planned,
    Copied,
    SetAside,
    Deleted,
    Restored,
}

impl Stage {
    fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Copied => "copied",
            Self::SetAside => "set_aside",
            Self::Deleted => "deleted",
            Self::Restored => "restored",
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct JobSummary {
    pub id: i64,
    pub mode: Mode,
    pub source: String,
    pub destination: String,
    pub created_at: String,
    pub total: usize,
    /// Files in the new library, counting exact copies once.
    pub copied: usize,
    /// Files that still need work before the organising is complete.
    pub unfinished: usize,
    pub failed: usize,
    pub set_aside: usize,
    pub set_aside_bytes: u64,
    pub deleted: usize,
    pub restored: usize,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct Failure {
    pub path: RelPath,
    pub error: String,
}

struct Job {
    id: i64,
    mode: Mode,
    source_root: PathBuf,
    destination_root: PathBuf,
    aside_name: String,
}

struct JobFile {
    id: i64,
    source: RelPath,
    destination: RelPath,
    stamp: Stamp,
    hash: Option<String>,
}

impl JobFile {
    fn hash(&self) -> Result<Hash, JobError> {
        self.hash
            .as_deref()
            .and_then(|hex| Hash::from_hex(hex).ok())
            .ok_or_else(|| JobError::Damaged(format!("no hash for {}", self.source.as_str())))
    }
}

impl Job {
    fn source(&self, file: &JobFile) -> PathBuf {
        file.source.on_disk(&self.source_root)
    }

    fn destination(&self, file: &JobFile) -> PathBuf {
        file.destination.on_disk(&self.destination_root)
    }

    fn aside_root(&self) -> PathBuf {
        self.source_root.join(SET_ASIDE_FOLDER).join(&self.aside_name)
    }

    fn aside(&self, file: &JobFile) -> PathBuf {
        file.source.on_disk(&self.aside_root())
    }

    fn partial(&self, file: &JobFile) -> PathBuf {
        let folder = file.destination.parent().on_disk(&self.destination_root);
        folder.join(format!(".kestrel-unfinished-{}-{}", self.aside_name, file.id))
    }

    fn ensure_reachable(&self) -> Result<(), JobError> {
        match [&self.source_root, &self.destination_root].into_iter().find(|root| !root.is_dir()) {
            Some(missing) => Err(JobError::Unreachable(missing.clone())),
            None => Ok(()),
        }
    }

    /// The set-aside folder has a name of its own per job, so finding it proves
    /// this is the drive the originals are on, and not another one that was
    /// given the same letter or name.
    fn ensure_aside_reachable(&self) -> Result<(), JobError> {
        self.ensure_reachable()?;
        let aside = self.aside_root();
        if aside.is_dir() { Ok(()) } else { Err(JobError::AsideMissing(aside)) }
    }
}

/// The database of jobs, and the only thing that runs them.
pub struct Jobs {
    db: Connection,
}

impl Jobs {
    pub fn open(path: &Path) -> Result<Self, JobError> {
        let mut db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(5))?;
        // Two programs must never run the same job. FULL, and fullfsync on
        // macOS, make each recorded step survive a power cut.
        db.execute_batch(
            "PRAGMA locking_mode = EXCLUSIVE; PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL; PRAGMA fullfsync = ON; PRAGMA foreign_keys = ON;",
        )?;
        match db.query_row("PRAGMA user_version", [], |row| row.get(0))? {
            0 => {
                let setup = db.transaction()?;
                setup.execute_batch(SCHEMA)?;
                setup.pragma_update(None, "user_version", SCHEMA_VERSION)?;
                setup.commit()?;
            }
            SCHEMA_VERSION => {}
            _ => return Err(JobError::NewerDatabase),
        }
        Ok(Self { db })
    }

    /// Records a whole plan. No file is touched until `run`.
    pub fn create(
        &mut self,
        mode: Mode,
        source_root: &Path,
        destination_root: &Path,
        planned: &[PlannedFile],
    ) -> Result<i64, JobError> {
        if planned.is_empty() {
            return Err(JobError::Empty);
        }
        let text = |path: &Path| path.to_str().map(str::to_owned).ok_or(JobError::UnreadableRoot);
        let now = Local::now();
        let transaction = self.db.transaction()?;
        transaction.execute(
            "INSERT INTO job (mode, source_root, destination_root, aside_name, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                mode.as_str(),
                text(source_root)?,
                text(destination_root)?,
                // Unique even if the database is lost and ids start over.
                now.format("%Y-%m-%d %H.%M.%S%.3f").to_string(),
                now.to_rfc3339(),
            ],
        )?;
        let job_id = transaction.last_insert_rowid();
        {
            let mut insert = transaction.prepare(
                "INSERT INTO file (job_id, source, destination, size, modified_ns, stage)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for file in planned {
                insert.execute(params![
                    job_id,
                    file.source.as_str(),
                    file.destination.as_str(),
                    file.stamp.size,
                    file.stamp.modified_ns,
                    Stage::Planned.as_str(),
                ])?;
            }
        }
        transaction.commit()?;
        Ok(job_id)
    }

    /// Copies and verifies every file, and for a move sets the originals aside.
    /// Run it again to continue after a stop or to retry failures.
    pub fn run(&mut self, job_id: i64, monitor: &Monitor) -> Result<(), JobError> {
        let job = self.job(job_id)?;
        job.ensure_reachable()?;
        self.ensure_space(&job)?;
        self.each_file(&job, Stage::Planned, Phase::Copying, monitor, |jobs, job, file| {
            let hash = files::copy_verified(
                &job.source(file),
                file.stamp,
                &job.destination(file),
                &job.partial(file),
            )?;
            jobs.record_copied(file, hash)
        })?;
        if job.mode == Mode::Move { self.set_aside_originals(&job, monitor) } else { Ok(()) }
    }

    fn set_aside_originals(&mut self, job: &Job, monitor: &Monitor) -> Result<(), JobError> {
        if self.files_at(job.id, Stage::Copied)?.is_empty() {
            return Ok(());
        }
        if self.files_at(job.id, Stage::SetAside)?.is_empty() {
            files::create_folder(Some(&job.aside_root()))?;
        }
        job.ensure_aside_reachable()?;
        self.each_file(job, Stage::Copied, Phase::SettingAside, monitor, |jobs, job, file| {
            let aside = job.aside(file);
            // Already moved, if we were stopped before recording it.
            if !files::exists(&aside)? || Stamp::read(&aside)? != file.stamp {
                let present = files::ensure_copy_present(&job.destination(file), file.stamp.size);
                if let Err(error) = present {
                    job.ensure_reachable()?;
                    jobs.record_stage(file, Stage::Planned)?;
                    return Err(error.into());
                }
                files::set_aside(&job.source(file), file.stamp, &aside)?;
            }
            jobs.record_stage(file, Stage::SetAside)
        })
    }

    /// Permanently deletes the originals of a move. Call only after the user
    /// has confirmed.
    pub fn delete_originals(&mut self, job_id: i64, monitor: &Monitor) -> Result<(), JobError> {
        let job = self.job(job_id)?;
        if self.files_at(job_id, Stage::SetAside)?.is_empty() {
            return Ok(());
        }
        job.ensure_aside_reachable()?;
        self.each_file(&job, Stage::SetAside, Phase::Deleting, monitor, |jobs, job, file| {
            let (aside, copy, hash) = (job.aside(file), job.destination(file), file.hash()?);
            if files::exists(&aside)? {
                files::delete_original(&aside, &copy, hash)?;
            } else {
                // Already deleted, if we were stopped before recording it.
                files::ensure_holds(&copy, hash)?;
            }
            jobs.record_stage(file, Stage::Deleted)
        })?;
        clear_set_aside_folders(&job);
        Ok(())
    }

    /// Puts set-aside originals back. The organised copies stay.
    pub fn restore_originals(&mut self, job_id: i64, monitor: &Monitor) -> Result<(), JobError> {
        let job = self.job(job_id)?;
        if self.files_at(job_id, Stage::SetAside)?.is_empty() {
            return Ok(());
        }
        job.ensure_aside_reachable()?;
        // Files still at `copied` may also be in the set-aside folder, if we were
        // stopped before recording it.
        for stage in [Stage::SetAside, Stage::Copied] {
            self.each_file(&job, stage, Phase::Restoring, monitor, |jobs, job, file| {
                let (source, aside) = (job.source(file), job.aside(file));
                // Already restored, if we were stopped before recording it.
                if files::exists(&aside)? || !files::exists(&source)? {
                    files::restore(&aside, &source)?;
                }
                jobs.record_stage(file, Stage::Restored)
            })?;
        }
        clear_set_aside_folders(&job);
        Ok(())
    }

    /// Runs `step` on every file at `stage`. One bad file does not stop the
    /// rest, but a missing or full drive does.
    fn each_file(
        &mut self,
        job: &Job,
        stage: Stage,
        phase: Phase,
        monitor: &Monitor,
        step: impl Fn(&Self, &Job, &JobFile) -> Result<(), JobError>,
    ) -> Result<(), JobError> {
        let files = self.files_at(job.id, stage)?;
        for (done, file) in files.iter().enumerate() {
            if monitor.is_cancelled() {
                return Ok(());
            }
            (monitor.report)(Progress {
                phase,
                done,
                total: Some(files.len()),
                current: Some(CurrentFile {
                    from: file.source.clone(),
                    to: file.destination.clone(),
                }),
            });
            match step(self, job, file) {
                Ok(()) => {}
                Err(JobError::File(error)) => {
                    job.ensure_reachable()?;
                    self.record_error(file, &error)?;
                    if error.is_disk_full() {
                        return Err(error.into());
                    }
                }
                Err(error) => return Err(error),
            }
        }
        monitor.report(phase, files.len(), Some(files.len()));
        Ok(())
    }

    fn ensure_space(&self, job: &Job) -> Result<(), JobError> {
        let needed: u64 = self.db.query_row(
            // Exact copies share a destination and take up space once.
            "SELECT coalesce(sum(size), 0) FROM (
                 SELECT max(size) AS size FROM file
                 WHERE job_id = ?1 AND stage = ?2 GROUP BY destination)",
            params![job.id, Stage::Planned.as_str()],
            |row| row.get(0),
        )?;
        let free = fs4::available_space(&job.destination_root)
            .map_err(|_| JobError::Unreachable(job.destination_root.clone()))?;
        match (needed + SPARE_BYTES).checked_sub(free) {
            Some(missing) if needed > 0 && missing > 0 => Err(JobError::NotEnoughSpace(missing)),
            _ => Ok(()),
        }
    }

    fn record_copied(&self, file: &JobFile, hash: Hash) -> Result<(), JobError> {
        self.db
            .prepare_cached("UPDATE file SET stage = ?2, hash = ?3, error = NULL WHERE id = ?1")?
            .execute(params![file.id, Stage::Copied.as_str(), hash.to_hex().as_str()])?;
        Ok(())
    }

    fn record_stage(&self, file: &JobFile, stage: Stage) -> Result<(), JobError> {
        self.db
            .prepare_cached("UPDATE file SET stage = ?2, error = NULL WHERE id = ?1")?
            .execute(params![file.id, stage.as_str()])?;
        Ok(())
    }

    fn record_error(&self, file: &JobFile, error: &FileError) -> Result<(), JobError> {
        self.db
            .prepare_cached("UPDATE file SET error = ?2 WHERE id = ?1")?
            .execute(params![file.id, error.to_string()])?;
        Ok(())
    }

    fn job(&self, id: i64) -> Result<Job, JobError> {
        let row = self
            .db
            .query_row(
                "SELECT mode, source_root, destination_root, aside_name FROM job WHERE id = ?1",
                [id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get(3)?,
                    ))
                },
            )
            .optional()?;
        let (mode, source, destination, aside_name) =
            row.ok_or_else(|| JobError::Damaged(format!("job {id} is missing")))?;
        Ok(Job {
            id,
            mode: Mode::parse(&mode)?,
            source_root: source.into(),
            destination_root: destination.into(),
            aside_name,
        })
    }

    fn files_at(&self, job_id: i64, stage: Stage) -> Result<Vec<JobFile>, JobError> {
        let mut query = self.db.prepare_cached(
            "SELECT id, source, destination, size, modified_ns, hash
             FROM file WHERE job_id = ?1 AND stage = ?2 ORDER BY id",
        )?;
        let files = query.query_map(params![job_id, stage.as_str()], |row| {
            Ok(JobFile {
                id: row.get(0)?,
                source: RelPath::from_stored(row.get(1)?),
                destination: RelPath::from_stored(row.get(2)?),
                stamp: Stamp { size: row.get(3)?, modified_ns: row.get(4)? },
                hash: row.get(5)?,
            })
        })?;
        Ok(files.collect::<Result<_, _>>()?)
    }

    /// Newest first.
    pub fn list(&self) -> Result<Vec<JobSummary>, JobError> {
        let mut query = self.db.prepare_cached(
            "SELECT job.id, mode, source_root, destination_root, created_at,
                    count(*),
                    count(DISTINCT CASE WHEN stage != 'planned' THEN destination END),
                    sum(stage = 'planned' OR (stage = 'copied' AND mode = 'move')),
                    sum(error IS NOT NULL),
                    sum(stage = 'set_aside'),
                    sum(CASE stage WHEN 'set_aside' THEN size ELSE 0 END),
                    sum(stage = 'deleted'),
                    sum(stage = 'restored')
             FROM job JOIN file ON file.job_id = job.id
             GROUP BY job.id ORDER BY job.id DESC",
        )?;
        let rows = query.query_map([], |row| Ok((row.get::<_, String>(1)?, summary(row)?)))?;
        rows.map(|row| {
            let (mode, summary) = row?;
            Ok(JobSummary { mode: Mode::parse(&mode)?, ..summary })
        })
        .collect()
    }

    pub fn failures(&self, job_id: i64) -> Result<Vec<Failure>, JobError> {
        let mut query = self.db.prepare_cached(
            "SELECT source, error FROM file WHERE job_id = ?1 AND error IS NOT NULL ORDER BY id",
        )?;
        let failures = query.query_map([job_id], |row| {
            Ok(Failure { path: RelPath::from_stored(row.get(0)?), error: row.get(1)? })
        })?;
        Ok(failures.collect::<Result<_, _>>()?)
    }
}

/// Everything but the mode, which needs its own error type to parse.
fn summary(row: &Row) -> rusqlite::Result<JobSummary> {
    let folder = |column| {
        Ok::<_, rusqlite::Error>(files::display(Path::new(&row.get::<_, String>(column)?)))
    };
    Ok(JobSummary {
        id: row.get(0)?,
        mode: Mode::Copy,
        source: folder(2)?,
        destination: folder(3)?,
        created_at: row.get(4)?,
        total: row.get(5)?,
        copied: row.get(6)?,
        unfinished: row.get(7)?,
        failed: row.get(8)?,
        set_aside: row.get(9)?,
        set_aside_bytes: row.get(10)?,
        deleted: row.get(11)?,
        restored: row.get(12)?,
    })
}

fn clear_set_aside_folders(job: &Job) {
    files::remove_empty_folders(&job.aside_root());
    files::remove_folder_if_empty(&job.source_root.join(SET_ASIDE_FOLDER));
}

#[cfg(test)]
#[path = "jobs_tests.rs"]
mod tests;

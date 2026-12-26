//! Turns calls from the window into calls on `kestrel_core`. No decisions here.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kestrel_core::duplicates::{self, Duplicates};
use kestrel_core::files::display;
use kestrel_core::folders::{self, FolderOverview};
use kestrel_core::jobs::{Failure, JobError, JobSummary, Jobs, Mode};
use kestrel_core::plan::{self, Choices, PlanError, Selection};
use kestrel_core::progress::{Monitor, Progress};
use kestrel_core::relpath::RelPath;
use kestrel_core::scan::{self, LeftAlone, OffLimits};
use kestrel_core::similar::{self, SimilarPhoto};
use serde::{Serialize, Serializer};
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt;
use ts_rs::TS;

use crate::sources::{self, Source, Space};
use crate::state::{AppState, Session};

/// Often enough to look alive, seldom enough not to slow the work down.
const REPORT_EVERY: Duration = Duration::from_millis(80);

#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    #[error(transparent)]
    Job(#[from] JobError),
    #[error(transparent)]
    OffLimits(#[from] OffLimits),
    #[error(transparent)]
    Plan(#[from] PlanError),
    #[error("{} can't be opened: {source}", display(path))]
    Folder { path: PathBuf, source: std::io::Error },
    #[error("Scan a folder first.")]
    NoSession,
    #[error("There is no preview for this file.")]
    NoPreview,
    #[error("The drives on this computer could not be listed: {0}")]
    Drives(#[from] sysinfo::Error),
    #[error("The folder could not be opened.")]
    Opener(#[from] tauri_plugin_opener::Error),
    #[error("Kestrel ran into an unexpected problem. No file was lost. Please try again.")]
    Crashed(#[from] tauri::Error),
}

impl Serialize for CommandError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

type Reply<T> = Result<T, CommandError>;

#[derive(Serialize, TS)]
#[ts(export)]
pub struct ScanResult {
    pub root: String,
    pub files: usize,
    pub left_alone: Vec<LeftAlone>,
    pub duplicates: Duplicates,
}

/// Runs slow work away from the window, so it never freezes.
async fn in_background<T: Send + 'static>(
    app: AppHandle,
    work: impl FnOnce(&AppState) -> Reply<T> + Send + 'static,
) -> Reply<T> {
    tauri::async_runtime::spawn_blocking(move || work(&app.state::<AppState>())).await?
}

/// Gives `work` a monitor that reports to the window and listens to `cancel`.
fn monitored<T>(
    state: &AppState,
    channel: &Channel<Progress>,
    work: impl FnOnce(&Monitor) -> T,
) -> T {
    state.cancelled.store(false, Ordering::Relaxed);
    let last: Mutex<Option<Instant>> = Mutex::new(None);
    let report = |progress: Progress| {
        // A busy lock means another thread is reporting right now.
        let Ok(mut last) = last.try_lock() else { return };
        if last.is_none_or(|at| at.elapsed() >= REPORT_EVERY) {
            *last = Some(Instant::now());
            // Fails only when the window is gone.
            let _ = channel.send(progress);
        }
    };
    work(&Monitor { report: &report, cancelled: &state.cancelled })
}

fn session(state: &AppState) -> Reply<Arc<Session>> {
    state.session().ok_or(CommandError::NoSession)
}

fn canonical(path: &Path) -> Reply<PathBuf> {
    path.canonicalize().map_err(|source| CommandError::Folder { path: path.to_path_buf(), source })
}

#[tauri::command]
pub async fn sources(app: AppHandle) -> Reply<Vec<Source>> {
    let pictures = app.path().picture_dir().ok();
    in_background(app, move |_| Ok(sources::list(pictures)?)).await
}

#[tauri::command]
pub async fn space(app: AppHandle, path: PathBuf) -> Reply<Option<Space>> {
    in_background(app, move |_| Ok(sources::space_at(&path)?)).await
}

/// `None` when cancelled.
#[tauri::command]
pub async fn scan(
    app: AppHandle,
    path: PathBuf,
    progress: Channel<Progress>,
) -> Reply<Option<ScanResult>> {
    in_background(app, move |state| {
        let root = canonical(&path)?;
        let found = monitored(state, &progress, |monitor| {
            let Some(scan) = scan::scan(&root, monitor)? else { return Ok(None) };
            let duplicates = duplicates::find(&scan, monitor);
            Ok::<_, OffLimits>(duplicates.map(|duplicates| (scan, duplicates)))
        })?;
        Ok(found.map(|(scan, duplicates)| {
            let result = ScanResult {
                root: display(&scan.root),
                files: scan.files.len(),
                left_alone: scan.left_alone.clone(),
                duplicates: duplicates.clone(),
            };
            let paths = scan.files.iter().map(|file| file.path.clone()).collect();
            state.set_session(Session { scan, duplicates, paths });
            result
        }))
    })
    .await
}

/// `None` when cancelled.
#[tauri::command]
pub async fn find_similar(
    app: AppHandle,
    progress: Channel<Progress>,
) -> Reply<Option<Vec<Vec<SimilarPhoto>>>> {
    in_background(app, move |state| {
        let session = session(state)?;
        let skip = session.duplicates.kept_by_extra().into_keys().collect();
        Ok(monitored(state, &progress, |monitor| similar::find(&session.scan, &skip, monitor)))
    })
    .await
}

#[tauri::command]
pub async fn folders(app: AppHandle, choices: Choices) -> Reply<FolderOverview> {
    in_background(app, move |state| {
        let session = session(state)?;
        let selection = Selection::new(&session.scan, &session.duplicates, &choices);
        Ok(folders::overview(&selection.files))
    })
    .await
}

#[tauri::command]
pub async fn photos_in(app: AppHandle, folder: RelPath) -> Reply<Vec<RelPath>> {
    in_background(app, move |state| {
        let session = session(state)?;
        let files = session.scan.files.iter().map(|file| &file.path);
        Ok(files.filter(|path| path.parent() == folder).cloned().collect())
    })
    .await
}

#[tauri::command]
pub async fn preview(app: AppHandle, path: RelPath) -> Reply<Response> {
    in_background(app, move |state| {
        let session = session(state)?;
        if !session.paths.contains(&path) {
            return Err(CommandError::NoPreview);
        }
        kestrel_core::preview::preview(&path.on_disk(&session.scan.root))
            .map(Response::new)
            .map_err(|_| CommandError::NoPreview)
    })
    .await
}

/// Records the plan and returns the new job. Touches no file.
#[tauri::command]
pub async fn create_job(
    app: AppHandle,
    mode: Mode,
    destination: PathBuf,
    choices: Choices,
    progress: Channel<Progress>,
) -> Reply<i64> {
    in_background(app, move |state| {
        let session = session(state)?;
        let destination = canonical(&destination)?;
        let selection = Selection::new(&session.scan, &session.duplicates, &choices);
        let planned = monitored(state, &progress, |monitor| {
            plan::plan(&session.scan, &selection, &choices, mode, &destination, monitor)
        })?;
        Ok(state.jobs().create(mode, &session.scan.root, &destination, &planned)?)
    })
    .await
}

async fn work_on_job(
    app: AppHandle,
    progress: Channel<Progress>,
    work: impl FnOnce(&mut Jobs, &Monitor) -> Result<(), JobError> + Send + 'static,
) -> Reply<()> {
    in_background(app, move |state| {
        let mut jobs = state.jobs();
        Ok(monitored(state, &progress, |monitor| work(&mut jobs, monitor))?)
    })
    .await
}

#[tauri::command]
pub async fn run_job(app: AppHandle, id: i64, progress: Channel<Progress>) -> Reply<()> {
    work_on_job(app, progress, move |jobs, monitor| jobs.run(id, monitor)).await
}

#[tauri::command]
pub async fn delete_originals(app: AppHandle, id: i64, progress: Channel<Progress>) -> Reply<()> {
    work_on_job(app, progress, move |jobs, monitor| jobs.delete_originals(id, monitor)).await
}

#[tauri::command]
pub async fn restore_originals(app: AppHandle, id: i64, progress: Channel<Progress>) -> Reply<()> {
    work_on_job(app, progress, move |jobs, monitor| jobs.restore_originals(id, monitor)).await
}

#[tauri::command]
pub async fn jobs(app: AppHandle) -> Reply<Vec<JobSummary>> {
    in_background(app, |state| Ok(state.jobs().list()?)).await
}

#[tauri::command]
pub async fn failures(app: AppHandle, id: i64) -> Reply<Vec<Failure>> {
    in_background(app, move |state| Ok(state.jobs().failures(id)?)).await
}

#[tauri::command]
pub async fn open_library(app: AppHandle, id: i64) -> Reply<()> {
    let opener = app.clone();
    in_background(app, move |state| {
        let library = state.jobs().list()?.into_iter().find(|job| job.id == id);
        if let Some(job) = library {
            opener.opener().open_path(job.destination, None::<&str>)?;
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub fn cancel(state: State<AppState>) {
    state.cancelled.store(true, Ordering::Relaxed);
}

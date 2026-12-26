//! What the app remembers while it is open. Everything that must survive a
//! crash is in the `Jobs` database instead.

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use kestrel_core::duplicates::Duplicates;
use kestrel_core::jobs::Jobs;
use kestrel_core::relpath::RelPath;
use kestrel_core::scan::Scan;

/// The folder being organised now.
pub struct Session {
    pub scan: Scan,
    pub duplicates: Duplicates,
    /// The only files the window may ask to see.
    pub paths: HashSet<RelPath>,
}

pub struct AppState {
    jobs: Mutex<Jobs>,
    session: Mutex<Option<Arc<Session>>>,
    pub cancelled: AtomicBool,
}

impl AppState {
    pub fn open(folder: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        std::fs::create_dir_all(folder)?;
        Ok(Self {
            jobs: Mutex::new(Jobs::open(&folder.join("kestrel.db"))?),
            session: Mutex::new(None),
            cancelled: AtomicBool::new(false),
        })
    }

    /// A panic in one command leaves nothing half-done here: the database rolls
    /// back by itself. So the lock is safe to reuse.
    pub fn jobs(&self) -> MutexGuard<'_, Jobs> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn session(&self) -> Option<Arc<Session>> {
        self.session.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn set_session(&self, session: Session) {
        let mut current = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        *current = Some(Arc::new(session));
    }
}

//! Progress reports and cancelling for work that takes a while.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use ts_rs::TS;

use crate::relpath::RelPath;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Finding,
    Dating,
    ComparingFiles,
    ComparingPictures,
    Planning,
    Copying,
    SettingAside,
    Deleting,
    Restoring,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct Progress {
    pub phase: Phase,
    pub done: usize,
    /// `None` while the amount of work is still unknown.
    pub total: Option<usize>,
    pub current: Option<CurrentFile>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct CurrentFile {
    pub from: RelPath,
    pub to: RelPath,
}

pub struct Monitor<'a> {
    pub report: &'a (dyn Fn(Progress) + Sync),
    pub cancelled: &'a AtomicBool,
}

impl Monitor<'_> {
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn report(&self, phase: Phase, done: usize, total: Option<usize>) {
        (self.report)(Progress { phase, done, total, current: None });
    }
}

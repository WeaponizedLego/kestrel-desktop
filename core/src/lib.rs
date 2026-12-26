//! Sorting photo collections into folders without ever losing a photo.
//!
//! Read `docs/safety.md` before changing `files` or `jobs`.

pub mod duplicates;
pub mod files;
pub mod folders;
pub mod jobs;
pub mod plan;
pub mod preview;
pub mod progress;
pub mod relpath;
pub mod scan;
pub mod similar;
pub mod taken;
mod workers;

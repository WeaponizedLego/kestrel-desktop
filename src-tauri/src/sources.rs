//! The drives and folders offered on the first screen.

use std::path::{Path, PathBuf};

use serde::Serialize;
use sysinfo::{Disk, Disks};
use ts_rs::TS;

#[derive(Serialize, TS)]
#[ts(export)]
pub struct Source {
    pub name: String,
    pub path: PathBuf,
    /// Only drives have a size.
    pub space: Option<Space>,
}

#[derive(Clone, Copy, Serialize, TS)]
#[ts(export)]
pub struct Space {
    pub free: u64,
    pub total: u64,
}

impl Space {
    fn of(disk: &Disk) -> Self {
        Self { free: disk.available_space(), total: disk.total_space() }
    }
}

/// The user's own drives, after their pictures folder.
pub fn list(pictures: Option<PathBuf>) -> Result<Vec<Source>, sysinfo::Error> {
    let pictures = pictures.filter(|path| path.is_dir()).map(|path| Source {
        name: "Pictures".to_owned(),
        path,
        space: None,
    });
    let disks = Disks::new_with_refreshed_list()?;
    let drives = disks.iter().filter(|disk| is_for_users(disk.mount_point())).map(|disk| Source {
        name: drive_name(disk),
        path: disk.mount_point().to_path_buf(),
        space: Some(Space::of(disk)),
    });
    Ok(pictures.into_iter().chain(drives).collect())
}

/// The drive that holds `path`, which is the one mounted closest to it.
pub fn space_at(path: &Path) -> Result<Option<Space>, sysinfo::Error> {
    let disks = Disks::new_with_refreshed_list()?;
    let holding = disks
        .iter()
        .filter(|disk| path.starts_with(disk.mount_point()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len());
    Ok(holding.map(Space::of))
}

/// macOS also lists its internal system volumes.
fn is_for_users(mount: &Path) -> bool {
    cfg!(windows) || mount.starts_with("/Volumes")
}

fn drive_name(disk: &Disk) -> String {
    let label = disk.name().to_string_lossy();
    let letter = disk.mount_point().to_string_lossy();
    let letter = letter.trim_end_matches('\\');
    match (cfg!(windows), label.is_empty()) {
        (true, true) => format!("Drive ({letter})"),
        (true, false) => format!("{label} ({letter})"),
        (false, _) => label.into_owned(),
    }
}

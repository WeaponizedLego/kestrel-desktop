//! Paths relative to a folder the user chose.
//!
//! Stored with `/` on every platform, so a drive that changes letter or moves
//! from a PC to a Mac still makes sense.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(transparent)]
pub struct RelPath(String);

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum FolderNameError {
    #[error("The folder name is empty.")]
    Empty,
    #[error("\"{0}\" can't be used as a folder name on every computer.")]
    NotPortable(String),
}

impl RelPath {
    /// The chosen folder itself.
    pub fn root() -> Self {
        Self(String::new())
    }

    /// `None` when the path is outside `root` or its name is not valid Unicode.
    pub fn from_disk(root: &Path, path: &Path) -> Option<Self> {
        let parts: Option<Vec<&str>> = path
            .strip_prefix(root)
            .ok()?
            .components()
            .map(|part| match part {
                Component::Normal(name) => name.to_str(),
                _ => None,
            })
            .collect();
        Some(Self(parts?.join("/")))
    }

    /// Reads a folder the user typed, such as `2004/Skagen`. Refuses names that
    /// would escape the destination or fail on another operating system.
    pub fn from_user(text: &str) -> Result<Self, FolderNameError> {
        let parts: Vec<&str> =
            text.split(['/', '\\']).map(str::trim).filter(|part| !part.is_empty()).collect();
        if parts.is_empty() {
            return Err(FolderNameError::Empty);
        }
        match parts.iter().find(|part| !is_portable(part)) {
            Some(part) => Err(FolderNameError::NotPortable((*part).to_owned())),
            None => Ok(Self(parts.join("/"))),
        }
    }

    /// Rebuilds a path that came out of our own database.
    pub(crate) fn from_stored(text: String) -> Self {
        Self(text)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn parts(&self) -> impl Iterator<Item = &str> {
        self.0.split('/').filter(|part| !part.is_empty())
    }

    pub fn file_name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or_default()
    }

    pub fn parent(&self) -> Self {
        Self(self.0.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned())
    }

    pub fn join(&self, name: &str) -> Self {
        if self.0.is_empty() { Self(name.to_owned()) } else { Self(format!("{}/{name}", self.0)) }
    }

    /// Joined part by part because Windows' long `\\?\` paths reject `/`.
    pub fn on_disk(&self, root: &Path) -> PathBuf {
        let mut path = root.to_path_buf();
        path.extend(self.parts());
        path
    }
}

fn is_portable(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().to_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    !reserved
        && !name.ends_with('.')
        && !name.contains(|c: char| c.is_control() || "<>:\"|?*".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_folders_are_tidied() {
        let folder = RelPath::from_user(" 2004 \\ Skagen/ ").unwrap();
        assert_eq!(folder.as_str(), "2004/Skagen");
    }

    #[test]
    fn user_folders_cannot_escape_or_break() {
        for bad in ["", " / ", "..", "a/../b", ".", "C:/photos", "con", "LPT1.old", "what?", "end."]
        {
            assert!(RelPath::from_user(bad).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn parent_and_name_of_a_root_file() {
        let file = RelPath::from_user("a.jpg").unwrap();
        assert_eq!(file.parent(), RelPath::root());
        assert_eq!(file.file_name(), "a.jpg");
        assert_eq!(RelPath::root().join("a.jpg"), file);
    }
}

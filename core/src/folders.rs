//! Describes each source folder and sorts folders into a few groups, so the
//! user answers once per group instead of once per folder.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::plan::UNKNOWN_DATE_FOLDER;
use crate::relpath::RelPath;
use crate::scan::{FoundFile, Kind};

/// Where the photos of one source folder should go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Placement {
    /// The same folder name as today.
    Keep,
    Named {
        folder: String,
    },
    /// `2004/2004-07`, one folder per month.
    ByMonth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FolderGroup {
    /// Has a good name and needs nothing.
    Fine,
    MissingYear,
    /// Named, at least partly, by a camera, phone or computer.
    CameraName,
    /// Too few dates to say anything.
    Unclear,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct FolderSummary {
    pub path: RelPath,
    pub group: FolderGroup,
    pub suggestion: Suggestion,
    pub photos: usize,
    pub videos: usize,
    pub undated: usize,
    #[ts(type = "string | null")]
    pub first: Option<NaiveDate>,
    #[ts(type = "string | null")]
    pub last: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct Suggestion {
    pub placement: Placement,
    /// What the user sees, such as `2004/2004-07` or `31 monthly folders`.
    pub label: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct YearCount {
    pub year: Option<i32>,
    pub files: usize,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct FolderOverview {
    pub folders: Vec<FolderSummary>,
    pub years: Vec<YearCount>,
    pub files: usize,
    pub bytes: u64,
}

pub fn overview(files: &[&FoundFile]) -> FolderOverview {
    let mut folders: BTreeMap<RelPath, Vec<&FoundFile>> = BTreeMap::new();
    let mut years: BTreeMap<i32, usize> = BTreeMap::new();
    let mut undated = 0;
    for file in files {
        folders.entry(file.path.parent()).or_default().push(file);
        match file.taken {
            Some(taken) => *years.entry(taken.year()).or_default() += 1,
            None if file.kind != Kind::Companion => undated += 1,
            None => {}
        }
    }
    let mut years: Vec<YearCount> =
        years.into_iter().map(|(year, files)| YearCount { year: Some(year), files }).collect();
    if undated > 0 {
        years.push(YearCount { year: None, files: undated });
    }
    FolderOverview {
        folders: folders.into_iter().map(|(path, files)| summarise(path, &files)).collect(),
        files: years.iter().map(|year| year.files).sum(),
        bytes: files.iter().map(|file| file.stamp.size).sum(),
        years,
    }
}

fn summarise(path: RelPath, files: &[&FoundFile]) -> FolderSummary {
    let count = |kind| files.iter().filter(|file| file.kind == kind).count();
    let (photos, videos) = (count(Kind::Photo), count(Kind::Video));
    let dates: Vec<NaiveDate> = files.iter().filter_map(|f| Some(f.taken?.date())).collect();
    let undated = photos + videos - dates.len();
    let (group, suggestion) = classify(&path, &dates, undated);
    FolderSummary {
        path,
        group,
        suggestion,
        photos,
        videos,
        undated,
        first: dates.iter().min().copied(),
        last: dates.iter().max().copied(),
    }
}

fn classify(path: &RelPath, dates: &[NaiveDate], undated: usize) -> (FolderGroup, Suggestion) {
    let name = path.parts().filter(|part| !is_generic(part)).collect::<Vec<_>>().join("/");
    let has_year = name
        .split(|c: char| !c.is_ascii_digit())
        .any(|digits| digits.len() == 4 && (digits.starts_with("19") || digits.starts_with("20")));
    let years = dates.iter().map(Datelike::year);
    let only_year = years.clone().min().filter(|year| Some(*year) == years.max());
    // With most dates missing, the known ones may not speak for the folder.
    let trusted = !dates.is_empty() && undated <= dates.len();

    if name.is_empty() {
        let group = if trusted { FolderGroup::CameraName } else { FolderGroup::Unclear };
        return (group, by_month(dates, undated));
    }
    let with_year = match only_year {
        Some(year) if trusted && !has_year => format!("{year}/{name}"),
        _ => name.clone(),
    };
    if name != path.as_str() {
        (FolderGroup::CameraName, named(with_year))
    } else if with_year != name {
        (FolderGroup::MissingYear, named(with_year))
    } else if has_year || trusted {
        (FolderGroup::Fine, Suggestion { placement: Placement::Keep, label: name })
    } else {
        (FolderGroup::Unclear, by_month(dates, undated))
    }
}

fn named(folder: String) -> Suggestion {
    Suggestion { label: folder.clone(), placement: Placement::Named { folder } }
}

fn by_month(dates: &[NaiveDate], undated: usize) -> Suggestion {
    let mut targets: Vec<String> =
        dates.iter().map(|date| date.format("%Y/%Y-%m").to_string()).collect();
    if undated > 0 {
        targets.push(UNKNOWN_DATE_FOLDER.to_owned());
    }
    targets.sort_unstable();
    targets.dedup();
    let label = match targets.as_slice() {
        [only] => only.clone(),
        [.., last] if last == UNKNOWN_DATE_FOLDER && targets.len() == 2 => {
            format!("{} and {last}", targets[0])
        }
        many => format!("{} folders by month", many.len()),
    };
    Suggestion { placement: Placement::ByMonth, label }
}

/// Names that cameras, phones and computers hand out by themselves.
pub(crate) fn is_generic(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "dcim",
        "camera",
        "camera roll",
        "saved pictures",
        "pictures",
        "photos",
        "images",
        "img",
        "misc",
        "downloads",
        "desktop",
        "new folder",
        "untitled folder",
        "billeder",
        "kamera",
        "ny mappe",
        "overførsler",
        "skrivebord",
    ];
    let lower = name.to_lowercase();
    // "New folder (2)" and "untitled folder 3".
    let base = lower.trim_end_matches(|c: char| c.is_ascii_digit() || " ()".contains(c));
    NAMES.contains(&base) || is_camera_folder(name)
}

/// The camera standard: three digits, then five characters, as in `100CANON`.
fn is_camera_folder(name: &str) -> bool {
    let (digits, rest) = name.split_at_checked(3).unwrap_or_default();
    digits.len() == 3
        && digits.bytes().all(|b| b.is_ascii_digit())
        && rest.len() == 5
        && rest.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_land_in_the_right_group() {
        use FolderGroup::{CameraName, Fine, MissingYear, Unclear};
        let july = &["2004-07-12", "2004-07-13"][..];
        let new_year = &["2004-12-30", "2005-01-02"][..];
        let cases = [
            ("Grandma's 80th", july, 0, MissingYear, "2004/Grandma's 80th"),
            ("Summer/Skagen", july, 0, MissingYear, "2004/Summer/Skagen"),
            ("Skagen 2004", july, 0, Fine, "Skagen 2004"),
            ("Skagen 2004", &[], 9, Fine, "Skagen 2004"),
            ("Winter trip", new_year, 0, Fine, "Winter trip"),
            ("DCIM/100CANON", july, 0, CameraName, "2004/2004-07"),
            ("DCIM/100CANON", july, 1, CameraName, "2004/2004-07 and Unknown date"),
            ("New folder (2)", new_year, 0, CameraName, "2 folders by month"),
            ("Skagen 2004/DCIM/100CANON", july, 0, CameraName, "Skagen 2004"),
            ("Skagen/DCIM", july, 0, CameraName, "2004/Skagen"),
            ("", new_year, 0, CameraName, "2 folders by month"),
            ("Scans", &[], 9, Unclear, "Unknown date"),
            ("Mixed", july, 9, Unclear, "2004/2004-07 and Unknown date"),
            ("DCIM", &[], 9, Unclear, "Unknown date"),
            // A house number is not a year.
            ("Villa 1234", july, 0, MissingYear, "2004/Villa 1234"),
        ];
        for (path, dates, undated, group, label) in cases {
            let folder =
                if path.is_empty() { RelPath::root() } else { RelPath::from_user(path).unwrap() };
            let dates: Vec<NaiveDate> = dates.iter().map(|date| date.parse().unwrap()).collect();
            let actual = classify(&folder, &dates, undated);
            assert_eq!((actual.0, actual.1.label.as_str()), (group, label), "{path:?}");
        }
    }

    #[test]
    fn real_names_are_not_generic() {
        for name in ["2004", "Mum", "Kamera museum", "123 Main", "Photos of Dad"] {
            assert!(!is_generic(name), "{name}");
        }
    }
}

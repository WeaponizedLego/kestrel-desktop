//! When a photo or video was taken, or an honest "unknown".
//!
//! The file's modified time is never used: copying a photo off an old computer
//! often sets it to the day of the copy.

use std::path::Path;

use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, Utc};
use nom_exif::{Exif, ExifDateTime, ExifTag, MediaKind, MediaParser, MediaSource, TrackInfoTag};

/// The oldest surviving photograph is from around 1826.
const FIRST_PHOTO_YEAR: i32 = 1826;

/// Dates a device reports when its clock was never set.
const UNSET_CLOCKS: [(i32, u32, u32); 3] = [(1904, 1, 1), (1970, 1, 1), (1980, 1, 1)];

pub fn taken_at(path: &Path, parser: &mut MediaParser) -> Option<NaiveDateTime> {
    from_metadata(path, parser)
        .filter(|taken| is_plausible(taken.date()))
        .or_else(|| from_name(path.file_stem()?.to_str()?)?.and_hms_opt(0, 0, 0))
}

fn from_metadata(path: &Path, parser: &mut MediaParser) -> Option<NaiveDateTime> {
    let source = MediaSource::open(path).ok()?;
    match source.kind() {
        // Only the "original" tag. The others hold the day of an edit or scan.
        MediaKind::Image => {
            let exif: Exif = parser.parse_exif(source).ok()?.into();
            match exif.get(ExifTag::DateTimeOriginal)?.as_datetime()? {
                ExifDateTime::Aware(taken) => Some(taken.naive_local()),
                ExifDateTime::Naive(taken) => Some(taken),
            }
        }
        MediaKind::Track => {
            let track = parser.parse_track(source).ok()?;
            match track.get(TrackInfoTag::CreateDate)?.as_datetime()? {
                // Videos store UTC. Near midnight that can be the wrong day.
                ExifDateTime::Aware(taken) if taken.offset().local_minus_utc() == 0 => {
                    Some(taken.with_timezone(&Local).naive_local())
                }
                ExifDateTime::Aware(taken) => Some(taken.naive_local()),
                ExifDateTime::Naive(taken) => Some(taken),
            }
        }
    }
}

/// Finds a date in names like `IMG_20040712_1530` or `2004-07-12 beach`.
fn from_name(name: &str) -> Option<NaiveDate> {
    // A scanner names files after the day of the scan, not of the photo.
    if name.to_lowercase().contains("scan") {
        return None;
    }
    let groups: Vec<&str> =
        name.split(|c: char| !c.is_ascii_digit()).filter(|group| !group.is_empty()).collect();
    let joined = groups
        .iter()
        .filter(|group| matches!(group.len(), 8 | 14))
        .find_map(|group| date_from(&group[..4], &group[4..6], &group[6..8]));
    joined.or_else(|| {
        groups.windows(3).find_map(|three| match three {
            [year, month, day] if (year.len(), month.len(), day.len()) == (4, 2, 2) => {
                // They must be neighbours, not numbers from across the name.
                ["-", "_", ".", " "]
                    .iter()
                    .any(|separator| name.contains(&[*year, *month, *day].join(separator)))
                    .then(|| date_from(year, month, day))?
            }
            _ => None,
        })
    })
}

fn date_from(year: &str, month: &str, day: &str) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)
        .filter(|date| is_plausible(*date))
}

fn is_plausible(date: NaiveDate) -> bool {
    // A day of slack for time zones.
    let tomorrow = Utc::now().date_naive().succ_opt().unwrap_or(NaiveDate::MAX);
    date.year() >= FIRST_PHOTO_YEAR
        && date <= tomorrow
        && !UNSET_CLOCKS.contains(&(date.year(), date.month(), date.day()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_in_names() {
        let cases = [
            ("IMG_20040712_153000", Some((2004, 7, 12))),
            ("20040712153000", Some((2004, 7, 12))),
            ("2004-07-12 beach", Some((2004, 7, 12))),
            ("IMG-20190304-WA0001", Some((2019, 3, 4))),
            ("DSC_0042", None),
            ("IMG_20041350", None),
            ("IMG_29990101", None),
            ("19700101_000000", None),
            ("Scan_20190304", None),
            ("2004 and 07 then 12", None),
        ];
        for (name, expected) in cases {
            let expected = expected.and_then(|(y, m, d)| NaiveDate::from_ymd_opt(y, m, d));
            assert_eq!(from_name(name), expected, "{name}");
        }
    }

    /// The smallest JPEG that carries one date tag.
    fn jpeg_with_date_tag(tag: u16, date: &str) -> Vec<u8> {
        let mut tiff = b"II*\0\x08\0\0\0".to_vec();
        // First directory: one entry, pointing at the Exif directory.
        tiff.extend([1, 0, 0x69, 0x87, 4, 0, 1, 0, 0, 0, 26, 0, 0, 0, 0, 0, 0, 0]);
        // Exif directory: one text entry of 20 bytes.
        tiff.extend([1, 0]);
        tiff.extend(tag.to_le_bytes());
        tiff.extend([2, 0, 20, 0, 0, 0, 44, 0, 0, 0, 0, 0, 0, 0]);
        tiff.extend(date.as_bytes());
        tiff.push(0);

        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        jpeg.extend(u16::try_from(tiff.len() + 8).unwrap().to_be_bytes());
        jpeg.extend(b"Exif\0\0");
        jpeg.extend(tiff);
        jpeg.extend([0xFF, 0xDA, 0, 2]);
        // Picture data, because the reader rejects implausibly small files.
        jpeg.extend([0; 4096]);
        jpeg.extend([0xFF, 0xD9]);
        jpeg
    }

    #[test]
    fn photo_metadata_wins_but_only_when_trustworthy() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("IMG_20100101.jpg");
        let cases = [
            (0x9003, "2004:07:12 15:30:00", "2004-07-12 15:30:00"),
            // Digitised: the day it was scanned. Falls back to the name.
            (0x9004, "2004:07:12 15:30:00", "2010-01-01 00:00:00"),
            // A clock that was never set.
            (0x9003, "1980:01:01 00:00:00", "2010-01-01 00:00:00"),
        ];
        for (tag, written, expected) in cases {
            #[allow(clippy::disallowed_methods)]
            std::fs::write(&path, jpeg_with_date_tag(tag, written)).unwrap();
            let taken = taken_at(&path, &mut MediaParser::new()).unwrap();
            assert_eq!(taken.to_string(), expected);
        }
    }
}

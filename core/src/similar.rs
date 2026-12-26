//! Finds photos that look alike but are different files. Only ever a question
//! for the user: a photo left out because of this stays where it is.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use image::imageops::FilterType;
use serde::Serialize;
use ts_rs::TS;

use crate::preview;
use crate::progress::{Monitor, Phase};
use crate::relpath::RelPath;
use crate::scan::{FoundFile, Kind, Scan};
use crate::workers;

/// How many of the 64 fingerprint bits may differ.
const MAX_DIFFERENCE: u32 = 4;
/// With one more band than allowed differences, two alike fingerprints always
/// share at least one whole band.
const BANDS: u32 = MAX_DIFFERENCE + 1;
const BAND_BITS: u32 = u64::BITS / BANDS;

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct SimilarPhoto {
    pub path: RelPath,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub taken: Option<String>,
}

#[derive(Clone, Copy)]
struct Look {
    fingerprint: u64,
    width: u32,
    height: u32,
}

/// Sets of photos that look alike, the most detailed first. `None` when
/// cancelled. Photos in `skip`, such as exact copies, are ignored.
pub fn find(
    scan: &Scan,
    skip: &HashSet<&RelPath>,
    monitor: &Monitor,
) -> Option<Vec<Vec<SimilarPhoto>>> {
    let photos: Vec<&FoundFile> = scan
        .files
        .iter()
        .filter(|file| file.kind == Kind::Photo && !skip.contains(&file.path))
        .collect();
    let looks = workers::map(
        &photos,
        Phase::ComparingPictures,
        monitor,
        || (),
        |(), file| look_at(&file.path.on_disk(&scan.root)),
    )?;
    let seen: Vec<(&FoundFile, Look)> =
        photos.into_iter().zip(looks).filter_map(|(file, look)| Some((file, look?))).collect();
    let fingerprints: Vec<u64> = seen.iter().map(|(_, look)| look.fingerprint).collect();
    Some(alike(&fingerprints).into_iter().map(|set| describe(&set, &seen)).collect())
}

fn describe(set: &[usize], seen: &[(&FoundFile, Look)]) -> Vec<SimilarPhoto> {
    let mut photos: Vec<SimilarPhoto> = set
        .iter()
        .map(|index| {
            let (file, look) = seen[*index];
            SimilarPhoto {
                path: file.path.clone(),
                width: look.width,
                height: look.height,
                bytes: file.stamp.size,
                taken: file.taken.map(|taken| taken.date().to_string()),
            }
        })
        .collect();
    photos.sort_by_key(|p| std::cmp::Reverse((u64::from(p.width) * u64::from(p.height), p.bytes)));
    photos
}

/// Describes whether each spot is brighter than its right-hand neighbour, which
/// survives resizing, recompressing and small edits. `None` for unreadable
/// files and for near-blank pictures, which would all look alike.
fn look_at(path: &Path) -> Option<Look> {
    let picture = preview::open(path).ok()?;
    let small = picture.resize_exact(9, 8, FilterType::Triangle).to_luma8();
    let mut fingerprint = 0;
    for y in 0..8 {
        for x in 0..8 {
            let brighter = small.get_pixel(x, y)[0] > small.get_pixel(x + 1, y)[0];
            fingerprint = fingerprint << 1 | u64::from(brighter);
        }
    }
    (8..=56).contains(&fingerprint.count_ones()).then_some(Look {
        fingerprint,
        width: picture.width(),
        height: picture.height(),
    })
}

/// Groups each photo with the ones close to it. Everything in a set is close to
/// its first photo, so sets can't chain from one picture to a different one.
fn alike(fingerprints: &[u64]) -> Vec<Vec<usize>> {
    let bands = |print: u64| {
        (0..BANDS).map(move |band| (band, print >> (band * BAND_BITS) & ((1 << BAND_BITS) - 1)))
    };
    let mut by_band: HashMap<(u32, u64), Vec<usize>> = HashMap::new();
    for (index, print) in fingerprints.iter().enumerate() {
        for band in bands(*print) {
            by_band.entry(band).or_default().push(index);
        }
    }
    let mut taken = vec![false; fingerprints.len()];
    let mut sets = Vec::new();
    for (first, print) in fingerprints.iter().enumerate() {
        if taken[first] {
            continue;
        }
        let mut set: Vec<usize> = bands(*print)
            .flat_map(|band| &by_band[&band])
            .copied()
            .filter(|other| {
                !taken[*other] && (print ^ fingerprints[*other]).count_ones() <= MAX_DIFFERENCE
            })
            .collect();
        set.sort_unstable();
        set.dedup();
        if set.len() > 1 {
            set.iter().for_each(|index| taken[*index] = true);
            sets.push(set);
        }
    }
    sets
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, Rgb, RgbImage};
    use std::sync::atomic::AtomicBool;

    #[test]
    fn close_fingerprints_group_without_chaining() {
        let far = u64::MAX;
        // 0b1111 is 4 from 0. 0xFF is 4 from 0b1111 but 8 from 0.
        assert_eq!(alike(&[0, 0b1111, 0xFF, far]), [vec![0, 1]]);
        // One changed bit in four different bands.
        assert_eq!(alike(&[0, 1 | 1 << 13 | 1 << 26 | 1 << 40]), [vec![0, 1]]);
        assert!(alike(&[]).is_empty());
    }

    #[test]
    fn a_smaller_version_is_found_and_the_best_comes_first() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let wave = |scale: f32| {
            DynamicImage::ImageRgb8(RgbImage::from_fn(640, 480, |x, y| {
                let level = ((x as f32 / scale).sin() * (y as f32 / 60.0).cos() + 1.0) * 127.0;
                Rgb([level as u8; 3])
            }))
        };
        wave(70.0).save(root.join("large.png")).unwrap();
        wave(70.0).resize(200, 150, FilterType::Triangle).save(root.join("a small.jpg")).unwrap();
        wave(25.0).save(root.join("different.png")).unwrap();
        DynamicImage::new_rgb8(64, 64).save(root.join("blank.png")).unwrap();
        DynamicImage::new_rgb8(80, 80).save(root.join("blank too.png")).unwrap();

        let cancelled = AtomicBool::new(false);
        let monitor = Monitor { report: &|_| {}, cancelled: &cancelled };
        let scan = crate::scan::scan(&root, &monitor).unwrap().unwrap();
        let sets = find(&scan, &HashSet::new(), &monitor).unwrap();
        let names: Vec<Vec<&str>> =
            sets.iter().map(|set| set.iter().map(|photo| photo.path.as_str()).collect()).collect();
        assert_eq!(names, [["large.png", "a small.jpg"]]);
    }
}

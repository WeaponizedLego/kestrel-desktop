//! Small pictures for recognising photos on screen.

use std::io::Cursor;
use std::path::Path;

use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader};

const EDGE: u32 = 480;

/// Opens a photo the right way up. Fails for formats `image` can't read, such
/// as HEIC and camera RAW.
pub(crate) fn open(path: &Path) -> Result<DynamicImage, ImageError> {
    let mut decoder = ImageReader::open(path)?.with_guessed_format()?.into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(orientation);
    Ok(picture)
}

/// A small JPEG of a photo.
pub fn preview(path: &Path) -> Result<Vec<u8>, ImageError> {
    let mut jpeg = Cursor::new(Vec::new());
    let small = open(path)?.thumbnail(EDGE, EDGE).to_rgb8();
    small.write_to(&mut jpeg, ImageFormat::Jpeg)?;
    Ok(jpeg.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_are_small_jpegs() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("wide.png");
        DynamicImage::new_rgba8(1000, 500).save(&path).unwrap();
        let jpeg = image::load_from_memory(&preview(&path).unwrap()).unwrap();
        assert_eq!((jpeg.width(), jpeg.height()), (480, 240));
    }
}

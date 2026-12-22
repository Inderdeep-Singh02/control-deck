//! The laptop's own wallpaper, for the phone's glass to sit on.

use image::codecs::jpeg::JpegEncoder;
use image::{ImageReader, RgbImage, imageops::FilterType};

const HEIGHT: u32 = 1100;
/// Dark enough that white text on glass is always readable.
const BRIGHTEST: u32 = 88;

fn open(path: &str) -> Option<RgbImage> {
    let image = ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let (width, height) = (image.width(), image.height());
    if height <= HEIGHT && width <= HEIGHT * 3 {
        return Some(image.into_rgb8());
    }
    Some(image.resize(HEIGHT * 3, HEIGHT, FilterType::Triangle).into_rgb8())
}

/// As a JPEG.
pub fn dimmed(path: &str) -> Option<Vec<u8>> {
    // Windows keeps a JPEG copy of whatever it shows, which covers formats we can't read ourselves.
    let mut image = open(path).or_else(|| {
        open(&format!("{}\\Microsoft\\Windows\\Themes\\TranscodedWallpaper", std::env::var("APPDATA").ok()?))
    })?;
    dim(&mut image);
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 86).encode_image(&image).ok()?;
    Some(jpeg)
}

fn dim(image: &mut RgbImage) {
    let mut histogram = [0u32; 256];
    for pixel in image.pixels() {
        let [r, g, b] = pixel.0.map(u32::from);
        histogram[((r * 299 + g * 587 + b * 114) / 1000) as usize] += 1;
    }
    let limit = image.width() as f64 * image.height() as f64 * 0.98;
    let mut seen = 0.0;
    let level = histogram.iter().position(|&count| {
        seen += count as f64;
        seen >= limit
    });
    let level = level.unwrap_or(255) as u32;
    let mut random = 0x9E37_79B9_7F4A_7C15u64;
    for pixel in image.pixels_mut() {
        // A little grain hides the bands that dimming leaves in gradients.
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        let grain = (random & 3) as i32 + (random >> 2 & 3) as i32 + (random >> 4 & 3) as i32 - 4;
        for value in &mut pixel.0 {
            let dimmed = if level > BRIGHTEST { *value as u32 * BRIGHTEST / level } else { *value as u32 };
            *value = (dimmed as i32 + grain).clamp(0, 255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bright_pictures_are_dimmed_and_dark_ones_left_alone() {
        let average = |start: u8| {
            let mut image = RgbImage::from_pixel(64, 64, image::Rgb([start; 3]));
            dim(&mut image);
            image.pixels().map(|p| p[0] as f64).sum::<f64>() / 4096.0
        };
        assert!((average(255) - 88.5).abs() < 2.0, "{}", average(255));
        assert!((average(40) - 40.5).abs() < 2.0, "{}", average(40));
    }
}

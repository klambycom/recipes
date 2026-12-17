use std::io::Cursor;

use image::codecs::jpeg::{JpegDecoder, JpegEncoder};
use image::codecs::png::{CompressionType, FilterType as PngFilterType, PngEncoder};
use image::codecs::webp::WebPEncoder;
use image::{
    DynamicImage, GrayImage, ImageDecoder, ImageEncoder, ImageFormat, Luma, Rgb, RgbImage, Rgba,
    RgbaImage,
};
use recipe_image::{ImageError, Jpeg, process};

fn photo(width: u32, height: u32) -> RgbImage {
    RgbImage::from_fn(width, height, |x, y| {
        Rgb([low_byte(x), low_byte(y), low_byte(x + y)])
    })
}

fn low_byte(n: u32) -> u8 {
    n.to_le_bytes()[0]
}

fn encode_jpeg(image: &RgbImage) -> Vec<u8> {
    let mut bytes = Vec::new();
    image
        .write_with_encoder(JpegEncoder::new_with_quality(&mut bytes, 90))
        .unwrap();
    bytes
}

fn png(image: &DynamicImage) -> Vec<u8> {
    let mut bytes = Vec::new();
    image
        .write_with_encoder(PngEncoder::new(&mut bytes))
        .unwrap();
    bytes
}

fn webp(image: &DynamicImage) -> Vec<u8> {
    let mut bytes = Vec::new();
    image
        .write_with_encoder(WebPEncoder::new_lossless(&mut bytes))
        .unwrap();
    bytes
}

fn decode(jpeg: &Jpeg) -> DynamicImage {
    assert_eq!(image::guess_format(&jpeg.bytes).unwrap(), ImageFormat::Jpeg);
    let decoded = image::load_from_memory(&jpeg.bytes).unwrap();
    assert_eq!(
        (decoded.width(), decoded.height()),
        (jpeg.width, jpeg.height)
    );
    decoded
}

/// A TIFF-structured EXIF block with one entry: the orientation tag.
fn exif_with_orientation(orientation: u16) -> Vec<u8> {
    let mut exif = Vec::new();
    exif.extend_from_slice(b"II*\0");
    exif.extend_from_slice(&8u32.to_le_bytes()); // offset of the first IFD
    exif.extend_from_slice(&1u16.to_le_bytes()); // one entry
    exif.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation
    exif.extend_from_slice(&3u16.to_le_bytes()); // SHORT
    exif.extend_from_slice(&1u32.to_le_bytes()); // one value
    exif.extend_from_slice(&orientation.to_le_bytes());
    exif.extend_from_slice(&[0, 0]); // padding of the value field
    exif.extend_from_slice(&0u32.to_le_bytes()); // no next IFD
    exif
}

/// Bytes shaped like an ICC profile header for an RGB profile. The decoder
/// and encoder copy it as is, so it doesn't need to be a usable profile.
fn rgb_icc_profile() -> Vec<u8> {
    let mut profile = vec![0u8; 132];
    profile[..4].copy_from_slice(&132u32.to_be_bytes());
    profile[12..16].copy_from_slice(b"mntr");
    profile[16..20].copy_from_slice(b"RGB ");
    profile[20..24].copy_from_slice(b"XYZ ");
    profile[36..40].copy_from_slice(b"acsp");
    profile
}

fn jpeg_metadata(bytes: &[u8]) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let mut decoder = JpegDecoder::new(Cursor::new(bytes)).unwrap();
    (
        decoder.icc_profile().unwrap(),
        decoder.exif_metadata().unwrap(),
    )
}

#[test]
fn shrinks_a_landscape_image_to_the_long_side() {
    let jpeg = process(&encode_jpeg(&photo(3000, 2000))).unwrap();
    assert_eq!((jpeg.width, jpeg.height), (1200, 800));
    decode(&jpeg);
}

#[test]
fn shrinks_a_portrait_image_to_the_long_side() {
    let jpeg = process(&encode_jpeg(&photo(1000, 3000))).unwrap();
    assert_eq!((jpeg.width, jpeg.height), (400, 1200));
    decode(&jpeg);
}

#[test]
fn never_enlarges_a_smaller_image() {
    let jpeg = process(&encode_jpeg(&photo(800, 600))).unwrap();
    assert_eq!((jpeg.width, jpeg.height), (800, 600));

    let tiny = process(&encode_jpeg(&photo(10, 10))).unwrap();
    assert_eq!((tiny.width, tiny.height), (10, 10));
}

#[test]
fn outputs_a_jpeg() {
    let jpeg = process(&encode_jpeg(&photo(64, 48))).unwrap();
    assert_eq!(jpeg.bytes[..2], [0xFF, 0xD8]);
    decode(&jpeg);
}

#[test]
fn accepts_png_and_webp() {
    let image = DynamicImage::ImageRgb8(photo(30, 20));
    for bytes in [png(&image), webp(&image)] {
        let jpeg = process(&bytes).unwrap();
        assert_eq!((jpeg.width, jpeg.height), (30, 20));
        assert_eq!(jpeg.bytes[..2], [0xFF, 0xD8]);
        decode(&jpeg);
    }
}

#[test]
fn flattens_transparency_onto_white() {
    let image = DynamicImage::ImageRgba8(RgbaImage::from_pixel(16, 16, Rgba([0, 0, 0, 0])));
    for bytes in [png(&image), webp(&image)] {
        let decoded = decode(&process(&bytes).unwrap()).into_rgb8();
        for pixel in decoded.pixels() {
            assert!(pixel.0.iter().all(|&c| c >= 250), "{pixel:?} is not white");
        }
    }
}

#[test]
fn applies_the_exif_orientation() {
    // A 40 × 20 image, left half red and right half blue, tagged as
    // "rotate 90° clockwise to display" (orientation 6).
    let image = RgbImage::from_fn(40, 20, |x, _| {
        if x < 20 {
            Rgb([255, 0, 0])
        } else {
            Rgb([0, 0, 255])
        }
    });
    let mut bytes = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut bytes, 90);
    encoder.set_exif_metadata(exif_with_orientation(6)).unwrap();
    image.write_with_encoder(encoder).unwrap();

    let jpeg = process(&bytes).unwrap();
    assert_eq!((jpeg.width, jpeg.height), (20, 40));

    // Rotated clockwise, the left (red) half ends up on top.
    let decoded = decode(&jpeg).into_rgb8();
    let top = decoded.get_pixel(10, 5).0;
    let bottom = decoded.get_pixel(10, 35).0;
    assert!(top[0] > 200 && top[2] < 60, "top is {top:?}");
    assert!(bottom[2] > 200 && bottom[0] < 60, "bottom is {bottom:?}");
}

#[test]
fn keeps_the_icc_profile_and_drops_exif() {
    let profile = rgb_icc_profile();
    let mut bytes = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut bytes, 90);
    encoder.set_icc_profile(profile.clone()).unwrap();
    encoder.set_exif_metadata(exif_with_orientation(1)).unwrap();
    photo(40, 30).write_with_encoder(encoder).unwrap();
    assert_eq!(
        jpeg_metadata(&bytes),
        (Some(profile.clone()), Some(exif_with_orientation(1)))
    );

    let jpeg = process(&bytes).unwrap();
    assert_eq!(jpeg_metadata(&jpeg.bytes), (Some(profile), None));
    assert!(!jpeg.bytes.windows(6).any(|w| w == b"Exif\0\0"));
}

#[test]
fn drops_an_icc_profile_for_another_colour_space() {
    let mut profile = rgb_icc_profile();
    profile[16..20].copy_from_slice(b"CMYK");
    let mut bytes = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut bytes, 90);
    encoder.set_icc_profile(profile).unwrap();
    photo(40, 30).write_with_encoder(encoder).unwrap();

    let jpeg = process(&bytes).unwrap();
    assert_eq!(jpeg_metadata(&jpeg.bytes), (None, None));
}

#[test]
fn rejects_an_image_over_40_megapixels() {
    // 8000 × 6000 = 48 MP. A PNG with only an IHDR chunk isn't enough: the
    // PNG decoder reads up to the first IDAT chunk before it reports the size.
    let image = DynamicImage::ImageLuma8(GrayImage::from_pixel(8000, 6000, Luma([128])));
    let mut bytes = Vec::new();
    image
        .write_with_encoder(PngEncoder::new_with_quality(
            &mut bytes,
            CompressionType::Fast,
            PngFilterType::NoFilter,
        ))
        .unwrap();

    assert!(matches!(process(&bytes), Err(ImageError::TooManyPixels)));
}

#[test]
fn rejects_other_formats() {
    let gif = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;".to_vec();
    let random: Vec<u8> = (0u32..4096)
        .map(|i| low_byte(i.wrapping_mul(2_654_435_761) >> 13))
        .collect();
    for bytes in [gif, random, Vec::new()] {
        assert!(
            matches!(process(&bytes), Err(ImageError::Unsupported)),
            "{:?}",
            &bytes[..bytes.len().min(8)]
        );
    }
}

#[test]
fn rejects_a_jpeg_cut_off_in_its_headers() {
    let bytes = encode_jpeg(&photo(64, 48));
    assert!(matches!(
        process(&bytes[..20]),
        Err(ImageError::Unsupported)
    ));
}

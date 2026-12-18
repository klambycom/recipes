use std::io::Cursor;

use image::codecs::jpeg::{JpegDecoder, JpegEncoder};
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, Rgb, RgbImage};
use recipe_image::{
    ImageError, Jpeg, THUMBNAIL_HEIGHT, THUMBNAIL_VERSION, THUMBNAIL_WIDTH, thumbnail,
};

const RED: Rgb<u8> = Rgb([255, 0, 0]);
const GREEN: Rgb<u8> = Rgb([0, 255, 0]);
const BLUE: Rgb<u8> = Rgb([0, 0, 255]);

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

fn decode(jpeg: &Jpeg) -> DynamicImage {
    assert_eq!(image::guess_format(&jpeg.bytes).unwrap(), ImageFormat::Jpeg);
    let decoded = image::load_from_memory(&jpeg.bytes).unwrap();
    assert_eq!(
        (decoded.width(), decoded.height()),
        (jpeg.width, jpeg.height)
    );
    decoded
}

fn assert_colour(image: &RgbImage, x: u32, y: u32, expected: Rgb<u8>) {
    let pixel = image.get_pixel(x, y);
    let close = pixel
        .0
        .iter()
        .zip(expected.0)
        .all(|(&a, b)| a.abs_diff(b) < 60);
    assert!(
        close,
        "pixel ({x}, {y}) is {pixel:?}, expected {expected:?}"
    );
}

#[test]
fn has_the_planned_settings() {
    assert_eq!((THUMBNAIL_WIDTH, THUMBNAIL_HEIGHT), (360, 270));
    assert_eq!(THUMBNAIL_VERSION, 1);
}

#[test]
fn crops_and_shrinks_a_landscape_image() {
    let jpeg = thumbnail(&encode_jpeg(&photo(1200, 600))).unwrap();
    assert_eq!((jpeg.width, jpeg.height), (360, 270));
    decode(&jpeg);
}

#[test]
fn crops_and_shrinks_a_portrait_image() {
    let jpeg = thumbnail(&encode_jpeg(&photo(900, 1200))).unwrap();
    assert_eq!((jpeg.width, jpeg.height), (360, 270));
    decode(&jpeg);
}

#[test]
fn shrinks_a_4_3_image() {
    let jpeg = thumbnail(&encode_jpeg(&photo(1200, 900))).unwrap();
    assert_eq!((jpeg.width, jpeg.height), (360, 270));
    decode(&jpeg);
}

#[test]
fn keeps_a_4_3_image_of_the_thumbnail_size() {
    let jpeg = thumbnail(&encode_jpeg(&photo(360, 270))).unwrap();
    assert_eq!((jpeg.width, jpeg.height), (360, 270));
    decode(&jpeg);
}

#[test]
fn crops_a_smaller_image_without_enlarging_it() {
    let jpeg = thumbnail(&encode_jpeg(&photo(200, 100))).unwrap();
    assert_eq!((jpeg.width, jpeg.height), (133, 100));
    decode(&jpeg);

    let portrait = thumbnail(&encode_jpeg(&photo(100, 300))).unwrap();
    assert_eq!((portrait.width, portrait.height), (100, 75));

    let tiny = thumbnail(&encode_jpeg(&photo(1, 1))).unwrap();
    assert_eq!((tiny.width, tiny.height), (1, 1));
}

#[test]
fn keeps_the_centre_of_a_landscape_image() {
    // 1200 × 600 crops to the middle 800 × 600 (x 200 to 1000): the red and
    // blue bands on the sides are cut off, only the green middle is left.
    let image = RgbImage::from_fn(1200, 600, |x, _| match x {
        0..200 => RED,
        200..1000 => GREEN,
        _ => BLUE,
    });
    let decoded = decode(&thumbnail(&encode_jpeg(&image)).unwrap()).into_rgb8();
    for x in [3, 180, 356] {
        assert_colour(&decoded, x, 135, GREEN);
    }
}

#[test]
fn keeps_the_centre_of_a_portrait_image() {
    // 900 × 1200 crops to the middle 900 × 675 (y 262 to 937).
    let image = RgbImage::from_fn(900, 1200, |_, y| match y {
        0..262 => RED,
        262..937 => GREEN,
        _ => BLUE,
    });
    let decoded = decode(&thumbnail(&encode_jpeg(&image)).unwrap()).into_rgb8();
    for y in [3, 135, 266] {
        assert_colour(&decoded, 180, y, GREEN);
    }
}

#[test]
fn keeps_the_icc_profile() {
    let mut profile = vec![0u8; 132];
    profile[..4].copy_from_slice(&132u32.to_be_bytes());
    profile[12..16].copy_from_slice(b"mntr");
    profile[16..20].copy_from_slice(b"RGB ");
    profile[20..24].copy_from_slice(b"XYZ ");
    profile[36..40].copy_from_slice(b"acsp");
    let mut bytes = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut bytes, 90);
    encoder.set_icc_profile(profile.clone()).unwrap();
    photo(800, 600).write_with_encoder(encoder).unwrap();

    let jpeg = thumbnail(&bytes).unwrap();
    let mut decoder = JpegDecoder::new(Cursor::new(&jpeg.bytes)).unwrap();
    assert_eq!(decoder.icc_profile().unwrap(), Some(profile));
}

#[test]
fn rejects_bytes_that_are_not_an_image() {
    let jpeg = encode_jpeg(&photo(64, 48));
    for bytes in [b"not an image".to_vec(), Vec::new(), jpeg[..20].to_vec()] {
        assert!(matches!(thumbnail(&bytes), Err(ImageError::Unsupported)));
    }
}

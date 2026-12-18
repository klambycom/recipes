//! Turns an uploaded recipe photo into the JPEG the app stores.
//!
//! [`process`] is pure: it takes the uploaded bytes and returns a new JPEG,
//! with no IO. It accepts JPEG, PNG and WebP, detected from the bytes, and:
//!
//! - rejects images over [`MAX_PIXELS`], or over [`MAX_DECODED_BYTES`] once
//!   decoded (16-bit images over 20 MP), before decoding the pixels;
//! - applies the EXIF orientation, so phone photos come out upright;
//! - flattens transparency onto white;
//! - shrinks the image so its long side is at most [`MAX_SIDE`] pixels, with
//!   the Catmull-Rom filter (close to Lanczos3 in quality, and faster); smaller
//!   images are never enlarged;
//! - encodes it as a JPEG at quality [`QUALITY`], keeping a JPEG's ICC colour
//!   profile and dropping all EXIF data (including GPS).
//!
//! [`thumbnail`] is pure too: it turns a stored JPEG into the recipe list's
//! thumbnail, cropped to 4:3 around the centre and shrunk to
//! [`THUMBNAIL_WIDTH`] × [`THUMBNAIL_HEIGHT`].

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{
    ColorType, DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits, Rgb,
    RgbImage,
};

/// The most pixels (width × height) an upload may have.
pub const MAX_PIXELS: u64 = 40_000_000;

/// The longest side of the stored image, in pixels.
pub const MAX_SIDE: u32 = 1200;

/// The JPEG quality of the stored image.
pub const QUALITY: u8 = 80;

/// The width of a thumbnail, in pixels: twice the widest slot in the list.
pub const THUMBNAIL_WIDTH: u32 = 360;

/// The height of a thumbnail, in pixels (4:3 with [`THUMBNAIL_WIDTH`]).
pub const THUMBNAIL_HEIGHT: u32 = 270;

/// The version of the thumbnail's settings. Raise it whenever the size, crop,
/// filter or quality of [`thumbnail`] changes: it is part of the thumbnail's
/// URL and `ETag`, so browsers don't keep showing an old thumbnail.
pub const THUMBNAIL_VERSION: u32 = 1;

/// The longest side the decoder accepts, a guard against decompression bombs
/// next to [`MAX_PIXELS`]. A longer image is rejected as having too many
/// pixels even when it is under [`MAX_PIXELS`], such as a 25 000 × 1 000
/// panorama.
const MAX_DECODE_SIDE: u32 = 20_000;

/// The largest decoded image, in bytes: [`MAX_PIXELS`] with four 8-bit
/// channels. An image with 16-bit channels is accepted only up to half as
/// many pixels, so the decoded image and its flattened RGB copy take about
/// 280 MB at most. That doesn't count the decoder's own working memory: a
/// progressive JPEG, for one, needs more while it decodes.
pub const MAX_DECODED_BYTES: u64 = MAX_PIXELS * 4;

/// The most memory the decoder may allocate: a decoded image at
/// [`MAX_DECODED_BYTES`], plus some room for the decoder's own buffers. In
/// `image` 0.25, `DynamicImage::from_decoder` doesn't charge the decoded
/// image against this limit (only `ImageReader::decode` does), so the check
/// of `total_bytes` in [`process`] is what caps it. This limit only bounds
/// what the PNG decoder allocates itself, such as its row buffers and
/// metadata chunks: the JPEG decoder gets only the maximum width and height
/// from the limits, and the WebP decoder doesn't use them. The flattened
/// copy is made after decoding, outside the limits, so a [`MAX_PIXELS`]
/// 8-bit RGBA image and its copy still fit.
const MAX_ALLOC: u64 = MAX_DECODED_BYTES + 64 * 1024 * 1024;

/// A processed image, ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Jpeg {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum ImageError {
    /// Not a JPEG, PNG or WebP image, or one that can't be decoded.
    #[error("the image is not a JPEG, PNG or WebP image that can be decoded")]
    Unsupported,
    /// Over [`MAX_PIXELS`], over [`MAX_DECODED_BYTES`] once decoded, or over
    /// the decoder's limits.
    #[error("the image has too many pixels")]
    TooManyPixels,
    /// Encoding the JPEG failed. Not expected to happen: it writes to memory.
    #[error("could not encode the JPEG")]
    Encode(#[source] image::ImageError),
}

/// Decodes an uploaded image and encodes it as the JPEG to store.
///
/// # Errors
///
/// [`ImageError::Unsupported`] for anything that isn't a decodable JPEG, PNG
/// or WebP image, [`ImageError::TooManyPixels`] for an image over
/// [`MAX_PIXELS`] or [`MAX_DECODED_BYTES`], and [`ImageError::Encode`] if
/// encoding fails.
pub fn process(bytes: &[u8]) -> Result<Jpeg, ImageError> {
    let decoded = decode(bytes)?;
    let image = shrink(flatten(decoded.image));
    let icc_profile = decoded
        .icc_profile
        .filter(|profile| icc_matches(profile, image.color()));
    encode(&image, icc_profile)
}

/// Makes the recipe list's thumbnail from a stored JPEG.
///
/// The input must be a JPEG made by [`process`]: it is not flattened,
/// shrunk to [`MAX_SIDE`] or checked further, so other images (such as a
/// PNG with transparency) may fail or come out wrong.
///
/// Crops the largest 4:3 region around the centre, then shrinks it to
/// exactly [`THUMBNAIL_WIDTH`] × [`THUMBNAIL_HEIGHT`] with the `image`
/// crate's fast thumbnail filter. A smaller crop is kept at its size, never
/// enlarged. The JPEG's ICC profile is kept.
///
/// # Errors
///
/// [`ImageError::Unsupported`] if the bytes don't decode and
/// [`ImageError::TooManyPixels`] if the image is over the decoder's limits
/// (neither is expected for a stored JPEG), and [`ImageError::Encode`] if
/// encoding fails.
pub fn thumbnail(jpeg: &[u8]) -> Result<Jpeg, ImageError> {
    let decoded = decode(jpeg)?;
    let image = decoded.image;
    let (width, height) = crop_4_3(image.width(), image.height());
    let x = (image.width() - width) / 2;
    let y = (image.height() - height) / 2;
    let mut image = image.crop_imm(x, y, width, height);
    if width > THUMBNAIL_WIDTH || height > THUMBNAIL_HEIGHT {
        image = image.thumbnail_exact(THUMBNAIL_WIDTH, THUMBNAIL_HEIGHT);
    }
    encode(&image, decoded.icc_profile)
}

/// The size of the largest 4:3 region of an image, rounded to whole pixels
/// and at least 1 × 1.
fn crop_4_3(width: u32, height: u32) -> (u32, u32) {
    let (w, h) = (u64::from(width), u64::from(height));
    let (crop_w, crop_h) = if w * 3 > h * 4 {
        ((h * 4 + 1) / 3, h)
    } else {
        (w, (w * 3 + 2) / 4)
    };
    let side = |crop: u64, full: u32| u32::try_from(crop).unwrap_or(full).clamp(1, full.max(1));
    (side(crop_w, width), side(crop_h, height))
}

struct Decoded {
    image: DynamicImage,
    icc_profile: Option<Vec<u8>>,
}

fn decode(bytes: &[u8]) -> Result<Decoded, ImageError> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| ImageError::Unsupported)?;
    let format = reader.format();
    if !matches!(
        format,
        Some(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP)
    ) {
        return Err(ImageError::Unsupported);
    }

    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);

    let mut decoder = reader
        .into_decoder()
        .map_err(|error| decode_error(&error))?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(ImageError::TooManyPixels);
    }
    if decoder.total_bytes() > MAX_DECODED_BYTES {
        return Err(ImageError::TooManyPixels);
    }

    // Broken metadata shouldn't reject a picture that decodes: fall back to
    // no rotation and no profile.
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let icc_profile = if format == Some(ImageFormat::Jpeg) {
        decoder.icc_profile().ok().flatten()
    } else {
        None
    };

    let mut image = DynamicImage::from_decoder(decoder).map_err(|error| decode_error(&error))?;
    image.apply_orientation(orientation);
    Ok(Decoded { image, icc_profile })
}

fn decode_error(error: &image::ImageError) -> ImageError {
    match error {
        image::ImageError::Limits(_) => ImageError::TooManyPixels,
        _ => ImageError::Unsupported,
    }
}

/// Puts an image with transparency on a white background. JPEG has no alpha
/// channel, and the encoder would otherwise drop it, showing whatever colour
/// the transparent pixels happen to have.
fn flatten(image: DynamicImage) -> DynamicImage {
    if !image.color().has_alpha() {
        return image;
    }
    let rgba = image.into_rgba8();
    let rgb = RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        Rgb([over_white(r, a), over_white(g, a), over_white(b, a)])
    });
    DynamicImage::ImageRgb8(rgb)
}

fn over_white(channel: u8, alpha: u8) -> u8 {
    let (channel, alpha) = (u32::from(channel), u32::from(alpha));
    let blended = (channel * alpha + 255 * (255 - alpha) + 127) / 255;
    u8::try_from(blended).unwrap_or(u8::MAX)
}

/// Shrinks the image so its long side is at most [`MAX_SIDE`], keeping the
/// aspect ratio. `DynamicImage::resize` would also enlarge a smaller image.
fn shrink(image: DynamicImage) -> DynamicImage {
    if image.width().max(image.height()) <= MAX_SIDE {
        return image;
    }
    image.resize(MAX_SIDE, MAX_SIDE, FilterType::CatmullRom)
}

/// Whether an ICC profile describes the colour space of the output: RGB, or
/// grey for a greyscale image (which the encoder keeps greyscale). A CMYK
/// JPEG is decoded to RGB, so its CMYK profile no longer applies.
fn icc_matches(profile: &[u8], color: ColorType) -> bool {
    let Some(space) = profile.get(16..20) else {
        return false;
    };
    let grey = matches!(
        color,
        ColorType::L8 | ColorType::La8 | ColorType::L16 | ColorType::La16
    );
    if grey {
        space == b"GRAY"
    } else {
        space == b"RGB "
    }
}

fn encode(image: &DynamicImage, icc_profile: Option<Vec<u8>>) -> Result<Jpeg, ImageError> {
    let mut bytes = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut bytes, QUALITY);
    if let Some(profile) = icc_profile {
        // The JPEG encoder always accepts a profile.
        let _ = encoder.set_icc_profile(profile);
    }
    image
        .write_with_encoder(encoder)
        .map_err(ImageError::Encode)?;
    Ok(Jpeg {
        bytes,
        width: image.width(),
        height: image.height(),
    })
}

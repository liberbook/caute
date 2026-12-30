//! Pictures as the chat sends them: a small preview that travels inside the
//! message, and the picture itself, re-encoded to a size the other side
//! receives without being asked.
//!
//! The rules are the classic app's (`resizeImageToStrSize`,
//! `resizeImageToDataSize` in its `Images.desktop.kt`): encode, and while the
//! result is too long scale the picture down by the square root of the excess,
//! at most by half a step. Re-encoding also drops whatever the camera wrote
//! into the file (place, device), as the classic app's does.

use std::io::Cursor;
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageDecoder, ImageFormat, ImageReader};

/// The longest preview (the whole `data:` URI, in characters) of a picture
/// or video message: `ComposeView.kt` asks for 14000.
pub const MAX_PREVIEW_CHARS: usize = 14_000;
/// The longest profile or group picture, as a `data:` URI (`UserProfileView.kt`).
pub const MAX_PROFILE_IMAGE_CHARS: usize = 12_500;
/// The largest picture file sent (`MAX_IMAGE_SIZE`, 255 KB).
pub const MAX_IMAGE_BYTES: usize = 261_120;
/// Received pictures and voice messages up to this size are downloaded
/// without asking (`MAX_IMAGE_SIZE_AUTO_RCV`, `MAX_VOICE_SIZE_AUTO_RCV`).
pub const AUTO_RECEIVE_IMAGE_BYTES: i64 = 2 * MAX_IMAGE_BYTES as i64;
/// The same for videos (`MAX_VIDEO_SIZE_AUTO_RCV`, 1023 KB).
pub const AUTO_RECEIVE_VIDEO_BYTES: i64 = 1_047_552;

/// The most pixels a picture the user sends may have: the same memory guard
/// as for pictures that are drawn (`caute-draw`), 64 megapixels.
const MAX_PIXELS: u64 = 64 * 1024 * 1024;
/// The longest side a picture may have, whatever its other side.
const MAX_SIDE: u32 = 32_768;

/// JPEG quality of previews and re-encoded pictures.
const QUALITY: u8 = 85;
/// A preview never needs more pixels than this on its longer side; scaling
/// to it first keeps the search for the right size short.
const PREVIEW_START: u32 = 480;

/// Why a picture could not be prepared; the text is for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureError(pub String);

impl std::fmt::Display for PictureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A picture file read into memory.
#[derive(Debug, Clone)]
pub struct Picture {
    image: DynamicImage,
    format: Option<ImageFormat>,
}

/// A picture ready to be stored and sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encoded {
    pub bytes: Vec<u8>,
    /// `jpg` or `png`.
    pub extension: &'static str,
}

impl Picture {
    /// Reads a picture, whatever its file name says it is, the right way up.
    pub fn open(path: &Path) -> Result<Self, PictureError> {
        let unreadable = |error: &dyn std::fmt::Display| PictureError(format!("{} is not a picture this program can read: {error}", path.display()));
        let reader = ImageReader::open(path)
            .and_then(ImageReader::with_guessed_format)
            .map_err(|error| PictureError(format!("cannot read {}: {error}", path.display())))?;
        let format = reader.format();
        let mut decoder = reader.into_decoder().map_err(|error| unreadable(&error))?;
        // Checked from the header, before a single pixel is decoded, so a
        // file that claims a huge size is refused at once instead of being
        // decoded into gigabytes of memory.
        let (width, height) = decoder.dimensions();
        if width > MAX_SIDE || height > MAX_SIDE || u64::from(width) * u64::from(height) > MAX_PIXELS {
            return Err(PictureError(format!(
                "{} is too large: {width}x{height} pixels, at most {} megapixels can be sent",
                path.display(),
                MAX_PIXELS / (1024 * 1024)
            )));
        }
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        // Room for the largest allowed picture at 16 bits per channel with alpha.
        limits.max_alloc = Some(MAX_PIXELS * 8);
        decoder.set_limits(limits).map_err(|error| unreadable(&error))?;
        // Cameras store the sensor's picture and how to turn it.
        let orientation = decoder.orientation().ok();
        let mut image = DynamicImage::from_decoder(decoder).map_err(|error| unreadable(&error))?;
        if let Some(orientation) = orientation {
            image.apply_orientation(orientation);
        }
        Ok(Self { image, format })
    }

    #[cfg(test)]
    pub fn from_image(image: DynamicImage) -> Self {
        Self { image, format: None }
    }

    /// An animation loses its movement when re-encoded, so it is sent as it is.
    pub fn is_animation_format(&self) -> bool {
        self.format == Some(ImageFormat::Gif)
    }

    pub fn size(&self) -> (u32, u32) {
        (self.image.width(), self.image.height())
    }

    /// The preview that travels inside a message: a JPEG as a `data:` URI of
    /// at most `max_chars` characters.
    pub fn preview(&self, max_chars: usize) -> Result<String, PictureError> {
        let start = fit_within(&self.image, PREVIEW_START);
        shrink_to(start, max_chars, |image| Ok(data_uri("jpg", &jpeg(image)?))).map(|(uri, _)| uri)
    }

    /// The middle square of the picture as a `data:` URI, for a profile or a group.
    pub fn avatar(&self, max_chars: usize) -> Result<String, PictureError> {
        let (width, height) = self.size();
        let side = width.min(height);
        let square = self.image.crop_imm((width - side) / 2, (height - side) / 2, side, side);
        shrink_to(fit_within(&square, PREVIEW_START), max_chars, |image| Ok(data_uri("jpg", &jpeg(image)?))).map(|(uri, _)| uri)
    }

    /// The picture as it is sent: at most `max_bytes`, a PNG when it has
    /// transparency and a JPEG otherwise.
    pub fn for_sending(&self, max_bytes: usize) -> Result<Encoded, PictureError> {
        // Looked for in the pixels: most screenshots have an alpha channel
        // with nothing in it, and a PNG would have to be scaled down further.
        let transparent = self.image.color().has_alpha() && self.image.pixels().any(|(_, _, pixel)| pixel[3] != u8::MAX);
        let encode = |image: &DynamicImage| if transparent { png(image) } else { jpeg(image) };
        let (bytes, _) = shrink_to(self.image.clone(), max_bytes, |image| encode(image).map(Bytes))?;
        Ok(Encoded { bytes: bytes.0, extension: if transparent { "png" } else { "jpg" } })
    }
}

/// Something with a length to keep under a limit.
trait Measured {
    fn length(&self) -> usize;
}

struct Bytes(Vec<u8>);

impl Measured for Bytes {
    fn length(&self) -> usize {
        self.0.len()
    }
}

impl Measured for String {
    fn length(&self) -> usize {
        self.len()
    }
}

/// Encodes `image`, scaling it down until the result fits `limit`.
fn shrink_to<T: Measured>(
    mut image: DynamicImage,
    limit: usize,
    encode: impl Fn(&DynamicImage) -> Result<T, PictureError>,
) -> Result<(T, (u32, u32)), PictureError> {
    loop {
        let encoded = encode(&image)?;
        let length = encoded.length();
        if length <= limit {
            return Ok((encoded, (image.width(), image.height())));
        }
        if image.width() <= 1 || image.height() <= 1 {
            return Err(PictureError("the picture cannot be made small enough".to_owned()));
        }
        let ratio = (length as f64 / limit as f64).sqrt().min(2.0);
        // Always a real step, so the loop ends even when rounding gives the same width.
        let width = ((f64::from(image.width()) / ratio) as u32).clamp(1, image.width() - 1);
        let height = (u64::from(image.height()) * u64::from(width) / u64::from(image.width())).max(1) as u32;
        image = image.resize_exact(width, height, FilterType::Triangle);
    }
}

/// The picture scaled so that its longer side is at most `side`.
fn fit_within(image: &DynamicImage, side: u32) -> DynamicImage {
    if image.width().max(image.height()) <= side {
        image.clone()
    } else {
        image.resize(side, side, FilterType::Triangle)
    }
}

/// JPEG has no transparency: what is transparent becomes white, not black.
fn jpeg(image: &DynamicImage) -> Result<Vec<u8>, PictureError> {
    let mut rgb = image::RgbImage::new(image.width(), image.height());
    for (target, source) in rgb.pixels_mut().zip(image.to_rgba8().pixels()) {
        let alpha = u32::from(source[3]);
        let over_white = |channel: u8| ((u32::from(channel) * alpha + 255 * (255 - alpha)) / 255) as u8;
        *target = image::Rgb([over_white(source[0]), over_white(source[1]), over_white(source[2])]);
    }
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, QUALITY)
        .encode_image(&rgb)
        .map_err(|error| PictureError(format!("the picture could not be encoded: {error}")))?;
    Ok(bytes)
}

fn png(image: &DynamicImage) -> Result<Vec<u8>, PictureError> {
    let mut bytes = Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, ImageFormat::Png)
        .map_err(|error| PictureError(format!("the picture could not be encoded: {error}")))?;
    Ok(bytes.into_inner())
}

/// `data:image/<kind>;base64,...`, the form the chat protocol carries pictures in.
pub fn data_uri(kind: &str, bytes: &[u8]) -> String {
    format!("data:image/{kind};base64,{}", base64(bytes))
}

/// Standard base64 with padding.
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let word = u32::from(chunk[0]) << 16 | u32::from(*chunk.get(1).unwrap_or(&0)) << 8 | u32::from(*chunk.get(2).unwrap_or(&0));
        for (index, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if index <= chunk.len() {
                out.push(ALPHABET[(word >> shift & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The bytes of standard base64 text; `None` when it is not base64.
#[cfg(test)]
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(u32::from(c - b'A')),
        b'a'..=b'z' => Some(u32::from(c - b'a') + 26),
        b'0'..=b'9' => Some(u32::from(c - b'0') + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    };
    let text = text.trim_end_matches('=').as_bytes();
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    for chunk in text.chunks(4) {
        if chunk.len() == 1 {
            return None;
        }
        let mut word = 0;
        for (index, c) in chunk.iter().enumerate() {
            word |= value(*c)? << (18 - 6 * index);
        }
        out.extend(word.to_be_bytes()[1..chunk.len()].iter());
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture that compresses badly, so the size limits really bite.
    fn noisy(width: u32, height: u32, alpha: bool) -> DynamicImage {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 24) as u8
        };
        if alpha {
            DynamicImage::ImageRgba8(image::RgbaImage::from_fn(width, height, |x, _| image::Rgba([next(), next(), next(), if x % 2 == 0 { 0 } else { 255 }])))
        } else {
            DynamicImage::ImageRgb8(image::RgbImage::from_fn(width, height, |_, _| image::Rgb([next(), next(), next()])))
        }
    }

    fn decode_uri(uri: &str) -> DynamicImage {
        let data = uri.strip_prefix("data:image/jpg;base64,").expect("a jpg data URI");
        image::load_from_memory(&base64_decode(data).unwrap()).unwrap()
    }

    #[test]
    fn base64_round_trips_with_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        for text in [&b"f"[..], b"fo", b"foo", b"\xff\x00\xfe\x01"] {
            assert_eq!(base64_decode(&base64(text)).as_deref(), Some(text));
        }
        assert_eq!(base64_decode("Z"), None);
        assert_eq!(base64_decode("Zm 9"), None);
    }

    #[test]
    fn a_preview_fits_the_limit_and_keeps_the_shape() {
        let picture = Picture::from_image(noisy(1600, 800, false));
        let uri = picture.preview(MAX_PREVIEW_CHARS).unwrap();
        assert!(uri.len() <= MAX_PREVIEW_CHARS, "{}", uri.len());
        // Noise is the worst case and still leaves something to look at.
        let small = decode_uri(&uri);
        assert!(small.width() >= 32, "{}", small.width());
        let shape = f64::from(small.width()) / f64::from(small.height());
        assert!((shape - 2.0).abs() < 0.15, "{shape}");
    }

    #[test]
    fn a_small_picture_is_not_scaled_for_its_preview() {
        let picture = Picture::from_image(DynamicImage::ImageRgb8(image::RgbImage::from_pixel(40, 30, image::Rgb([10, 120, 200]))));
        let small = decode_uri(&picture.preview(MAX_PREVIEW_CHARS).unwrap());
        assert_eq!((small.width(), small.height()), (40, 30));
    }

    #[test]
    fn an_avatar_is_the_middle_square() {
        let picture = Picture::from_image(noisy(300, 100, false));
        let uri = picture.avatar(MAX_PROFILE_IMAGE_CHARS).unwrap();
        assert!(uri.len() <= MAX_PROFILE_IMAGE_CHARS);
        let avatar = decode_uri(&uri);
        assert_eq!(avatar.width(), avatar.height());
    }

    #[test]
    fn pictures_are_sent_within_the_size_peers_receive_unasked() {
        let sent = Picture::from_image(noisy(1200, 900, false)).for_sending(MAX_IMAGE_BYTES).unwrap();
        assert_eq!(sent.extension, "jpg");
        assert!(sent.bytes.len() <= MAX_IMAGE_BYTES);
        assert_eq!(image::guess_format(&sent.bytes).unwrap(), ImageFormat::Jpeg);
        // A picture that fits is not scaled.
        let small = Picture::from_image(noisy(64, 64, false)).for_sending(MAX_IMAGE_BYTES).unwrap();
        assert_eq!(image::load_from_memory(&small.bytes).unwrap().width(), 64);
    }

    #[test]
    fn transparency_is_kept_in_the_file_and_white_in_the_preview() {
        let picture = Picture::from_image(noisy(64, 64, true));
        let sent = picture.for_sending(MAX_IMAGE_BYTES).unwrap();
        assert_eq!(sent.extension, "png");
        assert!(image::load_from_memory(&sent.bytes).unwrap().color().has_alpha());
        let preview = decode_uri(&picture.preview(MAX_PREVIEW_CHARS).unwrap()).to_rgb8();
        // Column 0 is fully transparent in the source.
        assert!(preview.get_pixel(0, 10).0.iter().all(|channel| *channel > 100));
    }

    // review: picture.rs:135
    #[test]
    fn a_picture_that_could_be_transparent_but_is_not_goes_as_a_jpeg() {
        // Screenshot tools write four channels, all of it opaque.
        let opaque = DynamicImage::ImageRgba8(noisy(1200, 900, false).to_rgba8());
        let sent = Picture::from_image(opaque).for_sending(MAX_IMAGE_BYTES).unwrap();
        let without = Picture::from_image(noisy(1200, 900, false)).for_sending(MAX_IMAGE_BYTES).unwrap();
        let width = |sent: &Encoded| image::load_from_memory(&sent.bytes).unwrap().width();
        assert_eq!((sent.extension, width(&sent)), ("jpg", width(&without)));
        // One pixel that shows what is behind it is enough to keep them.
        let mut hole = noisy(64, 64, false).to_rgba8();
        hole.get_pixel_mut(63, 63)[3] = 254;
        assert_eq!(Picture::from_image(DynamicImage::ImageRgba8(hole)).for_sending(MAX_IMAGE_BYTES).unwrap().extension, "png");
    }

    #[test]
    fn files_are_read_by_content_and_bad_ones_are_refused() {
        let folder = std::env::temp_dir().join(format!("caute-gateway-picture-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // A PNG under a misleading name.
        let path = folder.join("photo.jpg");
        noisy(20, 10, false).save_with_format(&path, ImageFormat::Png).unwrap();
        let picture = Picture::open(&path).unwrap();
        assert_eq!(picture.size(), (20, 10));
        assert!(!picture.is_animation_format());
        let text = folder.join("notes.png");
        std::fs::write(&text, b"not a picture").unwrap();
        assert!(Picture::open(&text).unwrap_err().0.contains("notes.png"));
        assert!(Picture::open(&folder.join("missing.png")).unwrap_err().0.contains("cannot read"));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// A PNG of only a signature, a header that claims 20000x20000 pixels and
    /// an empty data chunk.
    fn huge_png_header() -> Vec<u8> {
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = !0u32;
            for byte in bytes {
                crc ^= u32::from(*byte);
                for _ in 0..8 {
                    crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
                }
            }
            !crc
        }
        let mut chunk = b"IHDR".to_vec();
        chunk.extend(20_000u32.to_be_bytes());
        chunk.extend(20_000u32.to_be_bytes());
        chunk.extend([8, 6, 0, 0, 0]);
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(13u32.to_be_bytes());
        png.extend(&chunk);
        png.extend(crc32(&chunk).to_be_bytes());
        // The decoder reads up to the first data chunk before it answers.
        png.extend(0u32.to_be_bytes());
        png.extend(b"IDAT");
        png.extend(crc32(b"IDAT").to_be_bytes());
        png
    }

    #[test]
    fn a_picture_claiming_too_many_pixels_is_refused_before_decoding() {
        let folder = std::env::temp_dir().join(format!("caute-gateway-huge-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("huge.png");
        std::fs::write(&path, huge_png_header()).unwrap();
        let started = std::time::Instant::now();
        let error = Picture::open(&path).unwrap_err().0;
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        assert!(error.contains("too large") && error.contains("20000x20000") && error.contains("64 megapixels"), "{error}");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}

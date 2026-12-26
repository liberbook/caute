//! Pictures: decoding to a bitmap of the size it will be shown at, a
//! byte-bounded cache of such bitmaps, and writing PNG files.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Cursor;
use std::path::Path;
use std::rc::Rc;

use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader, RgbaImage};

use crate::geom::Size;

/// Refuse to decode images with more pixels than this (memory guard).
const MAX_PIXELS: u64 = 64 * 1024 * 1024;

/// A decoded image: 8-bit RGBA with colour premultiplied by alpha, which
/// makes both scaling and drawing correct at transparent edges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bitmap {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Bitmap {
    /// Wrap premultiplied RGBA bytes. `None` if the length does not match.
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Option<Self> {
        (rgba.len() == width as usize * height as usize * 4).then_some(Self { width, height, rgba })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn size(&self) -> Size {
        Size::new(self.width as i32, self.height as i32)
    }

    /// `width * height * 4` bytes, premultiplied.
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    /// Heap size in bytes, for cache accounting.
    pub fn byte_len(&self) -> usize {
        self.rgba.len()
    }
}

/// How a picture is fitted into a box of another shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fit {
    /// Whole picture visible, box not necessarily filled; never enlarged.
    Contain,
    /// Box filled completely; the overflowing sides are cropped evenly.
    Cover,
}

/// Read only the dimensions of an encoded image (cheap: header only).
pub fn image_size(encoded: &[u8]) -> Option<(u32, u32)> {
    ImageReader::new(Cursor::new(encoded)).with_guessed_format().ok()?.into_dimensions().ok()
}

/// The size a `natural` picture gets in a `max` box with [`Fit::Contain`]:
/// scaled down to fit, proportions kept, never enlarged, at least 1x1.
pub fn fit_size(natural: (u32, u32), max: (u32, u32)) -> (u32, u32) {
    let (nw, nh) = (u64::from(natural.0.max(1)), u64::from(natural.1.max(1)));
    let (mw, mh) = (u64::from(max.0.max(1)), u64::from(max.1.max(1)));
    if nw <= mw && nh <= mh {
        return (nw as u32, nh as u32);
    }
    // Compare nw/mw with nh/mh without division.
    if nw * mh >= nh * mw {
        (mw as u32, ((nh * mw + nw / 2) / nw).max(1) as u32)
    } else {
        (((nw * mh + nh / 2) / nh).max(1) as u32, mh as u32)
    }
}

/// Decode JPEG, PNG, GIF (first frame) or WebP and scale it for a box of
/// `width` x `height` pixels. With [`Fit::Contain`] the result is at most
/// that large; with [`Fit::Cover`] it is exactly that large.
pub fn decode_image(encoded: &[u8], width: u32, height: u32, fit: Fit) -> Option<Bitmap> {
    if width == 0 || height == 0 {
        return None;
    }
    let (natural_width, natural_height) = image_size(encoded)?;
    if natural_width == 0
        || natural_height == 0
        || u64::from(natural_width) * u64::from(natural_height) > MAX_PIXELS
    {
        return None;
    }
    // A file gets the memory its header asks for and no more: a GIF frame can
    // claim to be far larger than the picture it belongs to.
    let mut reader = ImageReader::new(Cursor::new(encoded)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(u64::from(natural_width) * u64::from(natural_height) * 8 + (1 << 20));
    reader.limits(limits);
    let image = reader.decode().ok()?;
    if (image.width(), image.height()) != (natural_width, natural_height) {
        return None;
    }
    let mut rgba = image.into_rgba8();
    premultiply(&mut rgba);
    let scaled = match fit {
        Fit::Contain => {
            let (w, h) = fit_size((natural_width, natural_height), (width, height));
            scale(rgba, w, h)
        }
        Fit::Cover => {
            // Crop to the box's proportions first, then scale.
            let (nw, nh) = (u64::from(natural_width), u64::from(natural_height));
            let (cw, ch) = if nw * u64::from(height) >= nh * u64::from(width) {
                (((nh * u64::from(width)) / u64::from(height)).max(1) as u32, natural_height)
            } else {
                (natural_width, ((nw * u64::from(height)) / u64::from(width)).max(1) as u32)
            };
            let cropped = image::imageops::crop_imm(
                &rgba,
                (natural_width - cw) / 2,
                (natural_height - ch) / 2,
                cw,
                ch,
            )
            .to_image();
            scale(cropped, width, height)
        }
    };
    Bitmap::from_rgba(scaled.width(), scaled.height(), scaled.into_raw())
}

/// Scale premultiplied pixels. Used for pictures and for emoji glyphs.
pub(crate) fn scale(image: RgbaImage, width: u32, height: u32) -> RgbaImage {
    if (image.width(), image.height()) == (width, height) {
        image
    } else if image.width() >= width.saturating_mul(2) {
        // Large reductions: box sampling is both faster and alias-free.
        image::imageops::thumbnail(&image, width, height)
    } else {
        DynamicImage::ImageRgba8(image).resize_exact(width, height, FilterType::Triangle).into_rgba8()
    }
}

pub(crate) fn premultiply(image: &mut RgbaImage) {
    for pixel in image.pixels_mut() {
        let alpha = u32::from(pixel.0[3]);
        if alpha != 255 {
            for channel in &mut pixel.0[..3] {
                *channel = ((u32::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
    }
}

/// The bytes of a `data:` URI with base64 content, such as
/// `data:image/jpg;base64,/9j/4AAQ...` (how chat thumbnails arrive).
/// The media type is not checked: the decoder looks at the bytes.
pub fn decode_data_uri(uri: &str) -> Option<Vec<u8>> {
    let rest = uri.trim().strip_prefix("data:")?;
    let (header, payload) = rest.split_once(',')?;
    header.rsplit(';').next().filter(|encoding| encoding.eq_ignore_ascii_case("base64"))?;
    base64_decode(payload)
}

/// Standard and URL-safe alphabets; padding and white space are optional.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 3);
    let (mut bits, mut count) = (0u32, 0u32);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}

/// A 64-bit FNV-1a hash, for building [`ImageCache`] keys from content.
pub fn hash_bytes(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

/// Identifies a picture at a display size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImageKey {
    /// Which picture: a hash of its bytes ([`hash_bytes`]) or any id that
    /// is unique in the application.
    pub source: u64,
    pub width: u32,
    pub height: u32,
    pub fit: Fit,
}

struct Entry {
    /// `None`: decoding failed; remembered so it is not tried every frame.
    bitmap: Option<Rc<Bitmap>>,
    last_used: u64,
}

struct CacheState {
    entries: HashMap<ImageKey, Entry>,
    bytes: usize,
    clock: u64,
}

/// Decoded pictures, least recently used dropped first once their total
/// size passes a limit. Bitmaps are shared (`Rc`), so one that is being
/// drawn stays alive even if the cache drops it.
pub struct ImageCache {
    limit: usize,
    state: RefCell<CacheState>,
}

impl std::fmt::Debug for ImageCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.state.borrow();
        f.debug_struct("ImageCache")
            .field("limit", &self.limit)
            .field("bytes", &state.bytes)
            .field("entries", &state.entries.len())
            .finish()
    }
}

impl ImageCache {
    /// A cache holding at most `limit` bytes of pixels.
    pub fn new(limit: usize) -> Self {
        Self { limit, state: RefCell::new(CacheState { entries: HashMap::new(), bytes: 0, clock: 0 }) }
    }

    /// Bytes of pixels held now.
    pub fn bytes(&self) -> usize {
        self.state.borrow().bytes
    }

    pub fn len(&self) -> usize {
        self.state.borrow().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&self) {
        let mut state = self.state.borrow_mut();
        state.entries.clear();
        state.bytes = 0;
    }

    /// The bitmap for `key`, made by `load` the first time. A failed load
    /// is remembered too.
    pub fn get_or_insert(&self, key: ImageKey, load: impl FnOnce() -> Option<Bitmap>) -> Option<Rc<Bitmap>> {
        {
            let state = &mut *self.state.borrow_mut();
            state.clock += 1;
            if let Some(entry) = state.entries.get_mut(&key) {
                entry.last_used = state.clock;
                return entry.bitmap.clone();
            }
        }
        // Not borrowed while loading: `load` may be slow and is foreign code.
        let bitmap = load().map(Rc::new);
        let state = &mut *self.state.borrow_mut();
        state.bytes += bitmap.as_ref().map_or(0, |b| b.byte_len());
        state.entries.insert(key, Entry { bitmap: bitmap.clone(), last_used: state.clock });
        while state.bytes > self.limit && state.entries.len() > 1 {
            let Some(oldest) = state
                .entries
                .iter()
                .filter(|(k, _)| **k != key)
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| *k)
            else {
                break;
            };
            if let Some(removed) = state.entries.remove(&oldest) {
                state.bytes -= removed.bitmap.map_or(0, |b| b.byte_len());
            }
        }
        bitmap
    }

    /// Decode `encoded` for a box of `width` x `height`, or return the
    /// cached result. `source` identifies the picture (see [`ImageKey`]).
    pub fn decode(&self, source: u64, encoded: &[u8], width: u32, height: u32, fit: Fit) -> Option<Rc<Bitmap>> {
        let key = ImageKey { source, width, height, fit };
        self.get_or_insert(key, || decode_image(encoded, width, height, fit))
    }
}

/// Encode a `0x00RRGGBB` pixel buffer as a PNG file.
pub fn encode_png(pixels: &[u32], width: u32, height: u32) -> Option<Vec<u8>> {
    let count = width as usize * height as usize;
    let rgb: Vec<u8> =
        pixels.get(..count)?.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
    let mut out = Vec::new();
    image::RgbImage::from_raw(width, height, rgb)?
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .ok()?;
    Some(out)
}

/// Write a `0x00RRGGBB` pixel buffer to a PNG file.
pub fn write_png(path: &Path, pixels: &[u32], width: u32, height: u32) -> std::io::Result<()> {
    let png = encode_png(pixels, width, height)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "buffer does not match the size"))?;
    std::fs::write(path, png)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn red_blue() -> Vec<u8> {
        // 4x2 image: left half red, right half blue.
        let pixels: Vec<u32> = [0xFF0000, 0xFF0000, 0x0000FF, 0x0000FF].repeat(2);
        encode_png(&pixels, 4, 2).unwrap()
    }

    #[test]
    fn png_round_trip_and_scaling() {
        let png = red_blue();
        assert_eq!(image_size(&png), Some((4, 2)));
        let same = decode_image(&png, 4, 2, Fit::Contain).unwrap();
        assert_eq!(&same.rgba()[..4], [255, 0, 0, 255]);
        assert_eq!(&same.rgba()[12..16], [0, 0, 255, 255]);
        let half = decode_image(&png, 2, 2, Fit::Contain).unwrap();
        assert_eq!((half.width(), half.height(), half.byte_len()), (2, 1, 8));
        assert_eq!(half.rgba(), [255, 0, 0, 255, 0, 0, 255, 255]);
        // Never enlarged when merely contained.
        assert_eq!(decode_image(&png, 100, 100, Fit::Contain).unwrap().size(), Size::new(4, 2));
    }

    #[test]
    fn cover_crops_to_the_box() {
        // A 2x2 box takes the middle two columns: one red, one blue.
        let cover = decode_image(&red_blue(), 2, 2, Fit::Cover).unwrap();
        assert_eq!(cover.size(), Size::new(2, 2));
        assert_eq!(&cover.rgba()[..8], [255, 0, 0, 255, 0, 0, 255, 255]);
        assert_eq!(decode_image(&red_blue(), 8, 8, Fit::Cover).unwrap().size(), Size::new(8, 8));
    }

    #[test]
    fn fit_keeps_proportions() {
        assert_eq!(fit_size((400, 200), (100, 100)), (100, 50));
        assert_eq!(fit_size((200, 400), (100, 100)), (50, 100));
        assert_eq!(fit_size((50, 20), (100, 100)), (50, 20));
        assert_eq!(fit_size((10_000, 1), (100, 100)), (100, 1));
        assert_eq!(fit_size((0, 0), (0, 0)), (1, 1));
    }

    #[test]
    fn rejects_garbage_and_empty_targets() {
        assert_eq!(image_size(b"not an image"), None);
        assert!(decode_image(b"not an image", 10, 10, Fit::Contain).is_none());
        assert!(decode_image(&red_blue(), 0, 5, Fit::Cover).is_none());
        assert!(encode_png(&[0; 3], 2, 2).is_none());
    }

    #[test]
    fn data_uris_and_base64() {
        assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64_decode("aGVs\nbG8").unwrap(), b"hello");
        assert_eq!(base64_decode("-_8").unwrap(), [0xfb, 0xff]);
        assert!(base64_decode("a$b").is_none());
        assert_eq!(decode_data_uri("data:text/plain;base64,aGVsbG8=").unwrap(), b"hello");
        assert_eq!(decode_data_uri("data:image/jpg;charset=x;BASE64,aGk=").unwrap(), b"hi");
        assert!(decode_data_uri("data:text/plain,hello").is_none());
        assert!(decode_data_uri("http://example.org/a.png").is_none());

        // A real picture through the whole path, as a chat thumbnail arrives.
        let png = red_blue();
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut encoded = String::from("data:image/png;base64,");
        for chunk in png.chunks(3) {
            let n = chunk.iter().fold(0u32, |n, b| (n << 8) | u32::from(*b)) << (8 * (3 - chunk.len()));
            for i in 0..=chunk.len() {
                encoded.push(alphabet[((n >> (18 - 6 * i)) & 63) as usize] as char);
            }
        }
        let bytes = decode_data_uri(&encoded).unwrap();
        assert_eq!(bytes, png);
        assert_eq!(decode_image(&bytes, 4, 2, Fit::Contain).unwrap().size(), Size::new(4, 2));
    }

    #[test]
    fn transparent_pixels_are_premultiplied() {
        let mut out = Vec::new();
        RgbaImage::from_raw(1, 1, vec![200, 100, 50, 128])
            .unwrap()
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .unwrap();
        let bitmap = decode_image(&out, 1, 1, Fit::Contain).unwrap();
        assert_eq!(bitmap.rgba(), [100, 50, 25, 128]);
    }

    #[test]
    fn cache_is_bounded_and_drops_the_least_recently_used() {
        let cache = ImageCache::new(40);
        let bitmap = || Bitmap::from_rgba(2, 2, vec![0; 16]);
        let key = |source| ImageKey { source, width: 2, height: 2, fit: Fit::Contain };
        let mut loads = 0;
        for source in [1, 2, 1, 3] {
            cache.get_or_insert(key(source), || {
                loads += 1;
                bitmap()
            });
        }
        assert_eq!(loads, 3, "the second request for 1 came from the cache");
        assert_eq!((cache.len(), cache.bytes()), (2, 32), "2 was the least recently used");
        cache.get_or_insert(key(1), || panic!("1 must still be cached"));
        // Failures are remembered and take no space.
        assert!(cache.get_or_insert(key(9), || None).is_none());
        assert!(cache.get_or_insert(key(9), || panic!("asked twice")).is_none());
        // One picture larger than the whole limit is still returned.
        let big = cache.get_or_insert(key(7), || Bitmap::from_rgba(4, 4, vec![0; 64])).unwrap();
        assert_eq!(big.byte_len(), 64);
        cache.clear();
        assert!(cache.is_empty() && cache.bytes() == 0);
    }

    /// A GIF of one colour whose only frame is `frame` pixels wide and high,
    /// in a picture ("screen") of `screen` pixels: LZW with a full table.
    fn gif_with_a_frame_larger_than_its_screen(screen: u16, frame: u16) -> Vec<u8> {
        let (mut data, mut acc, mut bits) = (Vec::new(), 0u32, 0u32);
        let mut put = |code: u32, width: u32, data: &mut Vec<u8>| {
            acc |= code << bits;
            bits += width;
            while bits >= 8 {
                data.push(acc as u8);
                acc >>= 8;
                bits -= 8;
            }
        };
        put(4, 3, &mut data);
        put(0, 3, &mut data);
        let pixels = u64::from(frame) * u64::from(frame);
        let (mut done, mut next, mut width) = (1u64, 6u32, 3u32);
        while done < pixels {
            // Code `next` is the run one longer than the one before.
            let code = next.min(4095);
            put(code, width, &mut data);
            done += u64::from(code - 4);
            if next < 4096 {
                next += 1;
            }
            if next == (1 << width) && width < 12 {
                width += 1;
            }
        }
        put(5, width, &mut data);
        put(0, 8, &mut data);
        let (s, f) = (screen.to_le_bytes(), frame.to_le_bytes());
        let mut gif = b"GIF89a".to_vec();
        gif.extend([s[0], s[1], s[0], s[1], 0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
        gif.extend([0x2C, 0, 0, 0, 0, f[0], f[1], f[0], f[1], 0, 2]);
        for chunk in data.chunks(255) {
            gif.push(chunk.len() as u8);
            gif.extend(chunk);
        }
        gif.extend([0, 0x3B]);
        gif
    }

    // second review: the size check read the screen, the decoder the frame
    #[test]
    fn a_frame_larger_than_its_picture_is_not_decoded() {
        let honest = gif_with_a_frame_larger_than_its_screen(40, 40);
        assert_eq!(image_size(&honest), Some((40, 40)));
        assert!(decode_image(&honest, 40, 40, Fit::Contain).is_some());
        let hostile = gif_with_a_frame_larger_than_its_screen(40, 4600);
        assert_eq!(image_size(&hostile), Some((40, 40)));
        assert!(hostile.len() < 20_000, "{}", hostile.len());
        assert_eq!(decode_image(&hostile, 40, 40, Fit::Contain), None);
    }
}

use crate::geom::Rect;
use crate::image::Bitmap;
use crate::theme::Color;

/// A borrowed pixel buffer of `0x00RRGGBB` values, row by row, as window
/// systems hand out for software presentation.
///
/// Every operation clips to the buffer and to the current clip rectangle
/// (see [`Canvas::push_clip`]), so callers may draw partly or wholly
/// outside either.
#[derive(Debug)]
pub struct Canvas<'a> {
    pixels: &'a mut [u32],
    width: u32,
    height: u32,
    clip: Rect,
    clips: Vec<Rect>,
}

/// Samples per pixel along each axis for [`Canvas::fill_shape`].
const SHAPE_SAMPLES: usize = 4;

impl<'a> Canvas<'a> {
    /// Wrap a buffer. Returns `None` if it is too small for the size.
    pub fn new(pixels: &'a mut [u32], width: u32, height: u32) -> Option<Self> {
        let fits = width <= i32::MAX as u32
            && height <= i32::MAX as u32
            && pixels.len() >= width as usize * height as usize;
        fits.then(|| Self {
            pixels,
            width,
            height,
            clip: Rect::new(0, 0, width as i32, height as i32),
            clips: Vec::new(),
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The whole canvas.
    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width as i32, self.height as i32)
    }

    /// The area drawing is limited to right now.
    pub fn clip(&self) -> Rect {
        self.clip
    }

    /// Limit drawing to `rect` (within the current clip) until the
    /// matching [`Canvas::pop_clip`].
    pub fn push_clip(&mut self, rect: Rect) {
        self.clips.push(self.clip);
        self.clip = self.clip.intersect(rect);
    }

    pub fn pop_clip(&mut self) {
        if let Some(previous) = self.clips.pop() {
            self.clip = previous;
        }
    }

    /// Whether anything drawn inside `rect` could be visible.
    pub fn is_visible(&self, rect: Rect) -> bool {
        self.clip.intersects(rect)
    }

    pub fn clear(&mut self, color: Color) {
        self.fill_rect(self.bounds(), color);
    }

    /// `rect` cut to the clip, as `(x0, y0, x1, y1)`; `None` if nothing is left.
    fn visible(&self, rect: Rect) -> Option<(usize, usize, usize, usize)> {
        let r = self.clip.intersect(rect);
        (!r.is_empty()).then(|| (r.x as usize, r.y as usize, r.right() as usize, r.bottom() as usize))
    }

    fn row(&mut self, y: usize, x0: usize, x1: usize) -> &mut [u32] {
        let start = y * self.width as usize;
        &mut self.pixels[start + x0..start + x1]
    }

    pub fn fill_rect(&mut self, rect: Rect, color: Color) {
        let Some((x0, y0, x1, y1)) = self.visible(rect) else {
            return;
        };
        let pixel = color.to_pixel();
        for y in y0..y1 {
            self.row(y, x0, x1).fill(pixel);
        }
    }

    /// Fill with a translucent colour; `alpha` 255 is opaque.
    pub fn fill_rect_alpha(&mut self, rect: Rect, color: Color, alpha: u8) {
        match alpha {
            0 => {}
            255 => self.fill_rect(rect, color),
            _ => {
                let Some((x0, y0, x1, y1)) = self.visible(rect) else {
                    return;
                };
                for y in y0..y1 {
                    for pixel in self.row(y, x0, x1) {
                        *pixel = blend(*pixel, color, u32::from(alpha));
                    }
                }
            }
        }
    }

    /// A one-pixel frame just inside `rect`.
    pub fn stroke_rect(&mut self, rect: Rect, color: Color) {
        if rect.is_empty() {
            return;
        }
        self.fill_rect(Rect::new(rect.x, rect.y, rect.w, 1), color);
        self.fill_rect(Rect::new(rect.x, rect.bottom() - 1, rect.w, 1), color);
        self.fill_rect(Rect::new(rect.x, rect.y, 1, rect.h), color);
        self.fill_rect(Rect::new(rect.right() - 1, rect.y, 1, rect.h), color);
    }

    /// Horizontal line, `thickness` pixels tall.
    pub fn hline(&mut self, x: i32, y: i32, length: i32, thickness: i32, color: Color) {
        self.fill_rect(Rect::new(x, y, length, thickness), color);
    }

    /// Vertical line, `thickness` pixels wide.
    pub fn vline(&mut self, x: i32, y: i32, length: i32, thickness: i32, color: Color) {
        self.fill_rect(Rect::new(x, y, thickness, length), color);
    }

    /// Fill a rectangle with rounded, anti-aliased corners.
    pub fn fill_rounded(&mut self, rect: Rect, radius: f32, color: Color) {
        self.rounded(rect, radius, color, 255, None);
    }

    pub fn fill_rounded_alpha(&mut self, rect: Rect, radius: f32, color: Color, alpha: u8) {
        self.rounded(rect, radius, color, alpha, None);
    }

    /// The outline of a rounded rectangle, `thickness` pixels wide, inside `rect`.
    pub fn stroke_rounded(&mut self, rect: Rect, radius: f32, thickness: f32, color: Color) {
        self.rounded(rect, radius, color, 255, Some(thickness.max(0.0)));
    }

    /// A filled disc inscribed in `rect`.
    pub fn fill_circle(&mut self, rect: Rect, color: Color) {
        self.fill_rounded(rect, rect.w.min(rect.h) as f32 / 2.0, color);
    }

    // Only the corner squares need per-pixel coverage; everything else is
    // solid spans, which keeps large bubbles as cheap as plain rectangles.
    fn rounded(&mut self, rect: Rect, radius: f32, color: Color, alpha: u8, stroke: Option<f32>) {
        if alpha == 0 || rect.is_empty() {
            return;
        }
        let Some((x0, y0, x1, y1)) = self.visible(rect) else {
            return;
        };
        let shape = Rounded::new(rect, radius);
        let band = shape.radius.ceil() as i32;
        let edge = stroke.map_or(0, |s| s.ceil() as i32);
        let (cx0, cx1) = (x0 as i32, x1 as i32);
        // A solid span, cut to the visible columns.
        let span = |canvas: &mut Self, y: usize, from: i32, to: i32| {
            let (from, to) = (from.max(cx0), to.min(cx1));
            if from < to {
                let row = canvas.row(y, from as usize, to as usize);
                if alpha == 255 {
                    row.fill(color.to_pixel());
                } else {
                    row.iter_mut().for_each(|p| *p = blend(*p, color, u32::from(alpha)));
                }
            }
        };
        let corner = |canvas: &mut Self, y: usize, from: i32, to: i32| {
            for x in from.max(cx0)..to.min(cx1) {
                let mut coverage = shape.coverage(x, y as i32, 0.0);
                if let Some(thickness) = stroke {
                    coverage -= shape.coverage(x, y as i32, thickness);
                }
                let a = (coverage * f32::from(alpha) + 0.5) as u32;
                if a > 0 {
                    let pixel = &mut canvas.row(y, x as usize, x as usize + 1)[0];
                    *pixel = blend(*pixel, color, a.min(255));
                }
            }
        };
        let left_end = (rect.x + band).min(rect.right());
        let right_start = (rect.right() - band).max(left_end);
        for y in y0..y1 {
            let yi = y as i32;
            let in_band = yi < rect.y + band || yi >= rect.bottom() - band;
            let on_edge = yi < rect.y + edge || yi >= rect.bottom() - edge;
            if in_band {
                corner(self, y, rect.x, left_end);
                corner(self, y, right_start, rect.right());
                if stroke.is_none() || on_edge {
                    span(self, y, left_end, right_start);
                }
            } else if stroke.is_none() || on_edge {
                span(self, y, rect.x, rect.right());
            } else {
                span(self, y, rect.x, rect.x + edge);
                span(self, y, (rect.right() - edge).max(rect.x + edge), rect.right());
            }
        }
    }

    /// Paint `color` through an 8-bit coverage mask (a glyph or an icon)
    /// whose top-left corner is at `(x, y)`.
    pub fn blend_mask(&mut self, x: i32, y: i32, width: u32, height: u32, coverage: &[u8], color: Color) {
        if coverage.len() < width as usize * height as usize || width > i32::MAX as u32 / 2 {
            return;
        }
        let Some((x0, y0, x1, y1)) = self.visible(Rect::new(x, y, width as i32, height.min(1 << 30) as i32))
        else {
            return;
        };
        let pixel_value = color.to_pixel();
        for row in y0..y1 {
            let mask_row = (row as i64 - i64::from(y)) as usize * width as usize;
            let mask_start = mask_row + (x0 as i64 - i64::from(x)) as usize;
            let mask = &coverage[mask_start..mask_start + (x1 - x0)];
            for (pixel, &alpha) in self.row(row, x0, x1).iter_mut().zip(mask) {
                match alpha {
                    0 => {}
                    255 => *pixel = pixel_value,
                    _ => *pixel = blend(*pixel, color, u32::from(alpha)),
                }
            }
        }
    }

    /// Draw a bitmap with its top-left corner at `(x, y)`.
    pub fn draw_bitmap(&mut self, bitmap: &Bitmap, x: i32, y: i32) {
        self.draw_bitmap_rounded(bitmap, x, y, 0.0);
    }

    /// Draw a bitmap with its corners rounded off (a radius of half the
    /// size gives a circle, for avatars).
    pub fn draw_bitmap_rounded(&mut self, bitmap: &Bitmap, x: i32, y: i32, radius: f32) {
        let (bw, bh) = (bitmap.width() as i32, bitmap.height() as i32);
        let rect = Rect::new(x, y, bw, bh);
        let Some((x0, y0, x1, y1)) = self.visible(rect) else {
            return;
        };
        let shape = Rounded::new(rect, radius);
        let band = shape.radius.ceil() as i32;
        let source = bitmap.rgba();
        for row in y0..y1 {
            let yi = row as i32;
            let src_row = (yi - y) as usize * bw as usize;
            let src_start = (src_row + (x0 as i32 - x) as usize) * 4;
            let src = &source[src_start..src_start + (x1 - x0) * 4];
            let in_band = band > 0 && (yi < y + band || yi >= y + bh - band);
            let line = self.row(row, x0, x1);
            for (i, (pixel, rgba)) in line.iter_mut().zip(src.as_chunks::<4>().0).enumerate() {
                let xi = x0 as i32 + i as i32;
                let mut mask = 256u32;
                if in_band && (xi < x + band || xi >= x + bw - band) {
                    mask = (shape.coverage(xi, yi, 0.0) * 256.0) as u32;
                    if mask == 0 {
                        continue;
                    }
                }
                *pixel = over(*pixel, rgba, mask);
            }
        }
    }

    /// Paint an arbitrary shape given as a predicate over points relative
    /// to `(x, y)`; edges are smoothed by sampling 4x4 times per pixel.
    /// Meant for small icons; cache the result of [`shape_mask`] if the
    /// same shape is drawn every frame.
    pub fn fill_shape(&mut self, x: f32, y: f32, width: f32, height: f32, color: Color, inside: impl Fn(f32, f32) -> bool) {
        let (mask, columns, rows) = shape_mask(x.fract(), y.fract(), width, height, inside);
        self.blend_mask(x.floor() as i32, y.floor() as i32, columns, rows, &mask, color);
    }
}

/// Rasterise a shape predicate into a coverage mask: `(mask, width, height)`.
/// `(dx, dy)` is the sub-pixel offset of the shape's box within the mask.
pub fn shape_mask(
    dx: f32,
    dy: f32,
    width: f32,
    height: f32,
    inside: impl Fn(f32, f32) -> bool,
) -> (Vec<u8>, u32, u32) {
    let columns = (dx + width).ceil().clamp(0.0, 4096.0) as usize;
    let rows = (dy + height).ceil().clamp(0.0, 4096.0) as usize;
    let step = 1.0 / SHAPE_SAMPLES as f32;
    let mut coverage = Vec::with_capacity(columns * rows);
    for row in 0..rows {
        for column in 0..columns {
            let mut hits = 0;
            for sample_y in 0..SHAPE_SAMPLES {
                let point_y = row as f32 + (sample_y as f32 + 0.5) * step - dy;
                for sample_x in 0..SHAPE_SAMPLES {
                    let point_x = column as f32 + (sample_x as f32 + 0.5) * step - dx;
                    hits += usize::from(inside(point_x, point_y));
                }
            }
            coverage.push((hits * 255 / (SHAPE_SAMPLES * SHAPE_SAMPLES)) as u8);
        }
    }
    (coverage, columns as u32, rows as u32)
}

/// A rounded rectangle as a distance function.
struct Rounded {
    cx: f32,
    cy: f32,
    half_w: f32,
    half_h: f32,
    radius: f32,
}

impl Rounded {
    fn new(rect: Rect, radius: f32) -> Self {
        let (half_w, half_h) = (rect.w as f32 / 2.0, rect.h as f32 / 2.0);
        let radius = if radius.is_finite() { radius.clamp(0.0, half_w.min(half_h)) } else { 0.0 };
        Self { cx: rect.x as f32 + half_w, cy: rect.y as f32 + half_h, half_w, half_h, radius }
    }

    /// How much of pixel `(x, y)` lies inside the shape shrunk by `inset`.
    fn coverage(&self, x: i32, y: i32, inset: f32) -> f32 {
        let radius = (self.radius - inset).max(0.0);
        let qx = (x as f32 + 0.5 - self.cx).abs() - (self.half_w - inset - radius);
        let qy = (y as f32 + 0.5 - self.cy).abs() - (self.half_h - inset - radius);
        let outside = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
        (0.5 - outside).clamp(0.0, 1.0)
    }
}

/// `dst + (src - dst) * alpha / 255` per channel, with rounding.
fn blend(dst: u32, src: Color, alpha: u32) -> u32 {
    let channel = |shift: u32, value: u8| {
        let d = (dst >> shift) & 0xFF;
        ((d * (255 - alpha) + u32::from(value) * alpha + 127) / 255) << shift
    };
    channel(16, src.0) | channel(8, src.1) | channel(0, src.2)
}

/// Premultiplied `rgba` over `dst`, additionally scaled by `mask` (0..=256).
fn over(dst: u32, rgba: &[u8], mask: u32) -> u32 {
    let alpha = u32::from(rgba[3]);
    if alpha == 255 && mask == 256 {
        return (u32::from(rgba[0]) << 16) | (u32::from(rgba[1]) << 8) | u32::from(rgba[2]);
    }
    if alpha == 0 {
        return dst;
    }
    let keep = 255 * 256 - alpha * mask;
    let channel = |shift: u32, value: u8| {
        let d = (dst >> shift) & 0xFF;
        (((u32::from(value) * mask * 255 + d * keep + 32640) / (255 * 256)).min(255)) << shift
    };
    channel(16, rgba[0]) | channel(8, rgba[1]) | channel(0, rgba[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color(255, 0, 0);

    #[test]
    fn fill_rect_clips_to_the_canvas() {
        let mut pixels = vec![0u32; 12];
        let mut canvas = Canvas::new(&mut pixels, 4, 3).unwrap();
        canvas.fill_rect(Rect::new(-2, -1, 4, 3), RED);
        canvas.fill_rect(Rect::new(3, 2, 100, 100), RED);
        canvas.fill_rect(Rect::new(10, 10, 5, 5), RED);
        canvas.fill_rect(Rect::new(i32::MAX, i32::MIN, i32::MAX, i32::MAX), RED);
        canvas.fill_rect(Rect::new(0, 0, -5, 5), RED);
        let r = RED.to_pixel();
        assert_eq!(pixels, [r, r, 0, 0, r, r, 0, 0, 0, 0, 0, r]);
    }

    #[test]
    fn clip_stack_limits_every_primitive() {
        let mut pixels = vec![0u32; 100];
        let mut canvas = Canvas::new(&mut pixels, 10, 10).unwrap();
        canvas.push_clip(Rect::new(2, 2, 4, 4));
        canvas.push_clip(Rect::new(4, 0, 10, 10));
        assert_eq!(canvas.clip(), Rect::new(4, 2, 2, 4));
        canvas.clear(RED);
        canvas.fill_rounded(Rect::new(0, 0, 10, 10), 0.0, RED);
        canvas.blend_mask(0, 0, 10, 10, &[255; 100], RED);
        canvas.pop_clip();
        canvas.pop_clip();
        canvas.pop_clip(); // One too many is harmless.
        assert_eq!(canvas.clip(), Rect::new(0, 0, 10, 10));
        let painted: Vec<usize> = (0..100).filter(|&i| pixels[i] != 0).collect();
        let expected: Vec<usize> = (2..6).flat_map(|y| (4..6).map(move |x| y * 10 + x)).collect();
        assert_eq!(painted, expected);
    }

    #[test]
    fn blend_mask_mixes_by_coverage() {
        let mut pixels = vec![0x00FF_FFFFu32; 4];
        let mut canvas = Canvas::new(&mut pixels, 4, 1).unwrap();
        // Mask is 3 wide, placed at x = 2: the last column is clipped.
        canvas.blend_mask(2, 0, 3, 1, &[255, 128, 255], Color(0, 0, 0));
        canvas.blend_mask(0, 0, 1, 1, &[0], Color(0, 0, 0));
        assert_eq!(pixels, [0x00FF_FFFF, 0x00FF_FFFF, 0, 0x007F_7F7F]);
    }

    #[test]
    fn rounded_rect_has_soft_corners_and_a_solid_middle() {
        let mut pixels = vec![0u32; 20 * 20];
        let mut canvas = Canvas::new(&mut pixels, 20, 20).unwrap();
        canvas.fill_rounded(Rect::new(0, 0, 20, 20), 8.0, Color::WHITE);
        let at = |x: usize, y: usize| pixels[y * 20 + x] & 0xFF;
        assert_eq!(at(0, 0), 0, "outside the corner arc");
        assert_eq!(at(10, 0), 255);
        assert_eq!(at(0, 10), 255);
        assert_eq!(at(10, 10), 255);
        assert!((1..255).contains(&at(2, 2)) || (1..255).contains(&at(1, 3)), "an anti-aliased pixel");
        // The four corners are mirror images.
        for (x, y) in [(1, 3), (2, 2), (0, 5)] {
            assert_eq!(at(x, y), at(19 - x, y));
            assert_eq!(at(x, y), at(x, 19 - y));
        }
    }

    #[test]
    fn stroke_leaves_the_inside_untouched() {
        let mut pixels = vec![0u32; 20 * 20];
        let mut canvas = Canvas::new(&mut pixels, 20, 20).unwrap();
        canvas.stroke_rounded(Rect::new(0, 0, 20, 20), 5.0, 1.0, Color::WHITE);
        let at = |x: usize, y: usize| pixels[y * 20 + x] & 0xFF;
        assert_eq!(at(10, 0), 255);
        assert_eq!(at(0, 10), 255);
        assert_eq!(at(19, 10), 255);
        assert_eq!(at(10, 19), 255);
        assert_eq!(at(10, 10), 0);
        assert_eq!(at(1, 10), 0);
        assert_eq!(at(5, 5), 0);
        assert_eq!(at(0, 0), 0);
    }

    #[test]
    fn bitmaps_blend_premultiplied_and_can_be_rounded() {
        let opaque = Bitmap::from_rgba(2, 1, vec![10, 20, 30, 255, 0, 0, 0, 0]).unwrap();
        let mut pixels = vec![0x00FF_FFFFu32; 2];
        Canvas::new(&mut pixels, 2, 1).unwrap().draw_bitmap(&opaque, 0, 0);
        assert_eq!(pixels, [0x000A_141E, 0x00FF_FFFF]);

        // Half-transparent white over black gives mid grey.
        let half = Bitmap::from_rgba(1, 1, vec![128, 128, 128, 128]).unwrap();
        let mut pixels = vec![0u32; 1];
        Canvas::new(&mut pixels, 1, 1).unwrap().draw_bitmap(&half, 0, 0);
        assert_eq!(pixels, [0x0080_8080]);

        let solid = Bitmap::from_rgba(16, 16, [255u8; 16 * 16 * 4].to_vec()).unwrap();
        let mut pixels = vec![0u32; 256];
        Canvas::new(&mut pixels, 16, 16).unwrap().draw_bitmap_rounded(&solid, 0, 0, 8.0);
        assert_eq!(pixels[0], 0, "corner is cut off");
        assert_eq!(pixels[8 * 16 + 8], 0x00FF_FFFF);
    }

    #[test]
    fn rejects_short_buffers() {
        let mut pixels = vec![0u32; 5];
        assert!(Canvas::new(&mut pixels, 3, 2).is_none());
    }
}

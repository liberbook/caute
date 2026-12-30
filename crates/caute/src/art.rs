//! The program's icon, drawn in code at any size: the window's icon, the
//! tray's, and (through `assets/`) the launcher's all show one design,
//! `assets/icon-source.svg`: a hash sign turned 45 degrees, four grey bars
//! woven over and under.
//!
//! The design is six rectangles under one rotation, so it is drawn here by
//! sampling each pixel (5 x 5 points) instead of shipping bitmaps. Two
//! things differ from the source, so it reads at tray sizes:
//!
//! - **Grey ramp by backdrop.** The source's bars are black, dark grey,
//!   mid grey and light grey; on a dark panel the first two vanish. On a
//!   dark backdrop the ramp is mirrored to light greys (same order of
//!   contrast, same weave), on a light one the source's own greys are kept.
//! - **Padding.** The source fills its box corner to corner; the tray icon
//!   keeps a margin so it lines up with its neighbours and is not clipped.
//!
//! The application icon (window, launcher) sits on a light rounded plate
//! with the source's own greys, so it reads on any desktop background.

use caute_ui::draw::{Canvas, Color, Rect};

const BADGE: u32 = 0xE5383B;
/// The plate behind the application icon.
const PLATE: u32 = 0xF4F4F4;

/// The source's greys, bar by bar: the two "vertical" bars, then the two
/// "horizontal" ones (`icon-source.svg`).
pub const SOURCE_RAMP: [u32; 4] = [0x000000, 0x8A8A8A, 0xC4C4C4, 0x505050];
/// The same order of lightness, mirrored for a dark backdrop: the darkest
/// source bar becomes the lightest. The darkest one stays clearly above a
/// dark panel (#2c2c2c here).
pub const DARK_BACKDROP_RAMP: [u32; 4] = [0xF2F2F2, 0x9A9A9A, 0x707070, 0xC1C1C1];

/// The rectangles of the source, in its 1024 box before the rotation, in
/// painting order, with the bar whose grey each one takes.
const SHAPES: [(f32, f32, f32, f32, usize); 6] = [
    (292.0, 52.0, 140.0, 920.0, 0),
    (592.0, 52.0, 140.0, 920.0, 1),
    (52.0, 292.0, 920.0, 140.0, 2),
    (52.0, 592.0, 920.0, 140.0, 3),
    // The weave: these crossings put the first pair of bars back on top.
    (292.0, 292.0, 140.0, 140.0, 0),
    (592.0, 592.0, 140.0, 140.0, 1),
];
/// How far the rotated design reaches from the centre, in source units:
/// the bars' end corners (e.g. (292, 52) turned by 45 degrees lands at
/// 512 - 481).
const REACH: f32 = 481.0;

/// The design, `side` pixels square, with straight alpha: the source's
/// box (`margin` = 0) or a box shrunk so the design keeps `margin` (a share
/// of `side`) free on each side.
fn design(side: u32, ramp: [u32; 4], margin: f32) -> Vec<u32> {
    const N: u32 = 5;
    let half = side as f32 / 2.0;
    // Pixels to source units around the centre.
    let unit = if margin <= 0.0 { 1024.0 / side as f32 } else { REACH / (half * (1.0 - 2.0 * margin)) };
    let (c, s) = (std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2);
    let mut out = vec![0u32; (side * side) as usize];
    for py in 0..side {
        for px in 0..side {
            let (mut r, mut g, mut b, mut hits) = (0u32, 0u32, 0u32, 0u32);
            for sy in 0..N {
                for sx in 0..N {
                    let x = (px as f32 + (sx as f32 + 0.5) / N as f32 - half) * unit;
                    let y = (py as f32 + (sy as f32 + 0.5) / N as f32 - half) * unit;
                    // Undo the rotation (45 degrees about the centre).
                    let (ux, uy) = (c * x + s * y + 512.0, -s * x + c * y + 512.0);
                    let top = SHAPES.iter().rev().find(|(x0, y0, w, h, _)| ux >= *x0 && ux < x0 + w && uy >= *y0 && uy < y0 + h);
                    if let Some(&(_, _, _, _, bar)) = top {
                        let colour = ramp[bar];
                        r += (colour >> 16) & 0xFF;
                        g += (colour >> 8) & 0xFF;
                        b += colour & 0xFF;
                        hits += 1;
                    }
                }
            }
            if hits > 0 {
                let alpha = hits * 255 / (N * N);
                out[(py * side + px) as usize] = (alpha << 24) | ((r / hits) << 16) | ((g / hits) << 8) | (b / hits);
            }
        }
    }
    out
}

/// Draws straight-alpha `over` onto straight-alpha `under`.
fn over(under: u32, over: u32) -> u32 {
    let (ua, oa) = ((under >> 24) as f32 / 255.0, (over >> 24) as f32 / 255.0);
    let a = oa + ua * (1.0 - oa);
    if a <= 0.0 {
        return 0;
    }
    let channel = |shift: u32| {
        let (u, o) = (((under >> shift) & 0xFF) as f32, ((over >> shift) & 0xFF) as f32);
        (((o * oa + u * ua * (1.0 - oa)) / a).round() as u32).min(255)
    };
    (((a * 255.0).round() as u32) << 24) | (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

/// The tray icon, `side` pixels square, `0xAARRGGBB` with straight alpha
/// on a transparent background; `dark_backdrop` picks the grey ramp. With
/// `unread`, a red dot top right, cut free of the bars by a clear ring.
pub fn tray_icon(side: u32, unread: bool, dark_backdrop: bool) -> Vec<u32> {
    let side = side.clamp(8, 512);
    let ramp = if dark_backdrop { DARK_BACKDROP_RAMP } else { SOURCE_RAMP };
    let mut pixels = design(side, ramp, 1.0 / 16.0);
    if side <= 24 {
        crisp(&mut pixels);
    }
    if unread {
        badge(&mut pixels, side);
    }
    pixels
}

/// At tray sizes a bar is two pixels across and, being diagonal, smears
/// into its neighbours: a steeper coverage ramp keeps its edges firm
/// (half-covered pixels lean to clear or solid).
fn crisp(pixels: &mut [u32]) {
    for pixel in pixels.iter_mut() {
        let a = (*pixel >> 24) as f32 / 255.0;
        let firm = ((a - 0.25) / 0.5).clamp(0.0, 1.0);
        *pixel = (((firm * 255.0).round() as u32) << 24) | (*pixel & 0xFF_FFFF);
    }
}

/// The red dot: about 45% of the side, in the top right corner, with a
/// transparent ring around it so it reads at 16 px.
fn badge(pixels: &mut [u32], side: u32) {
    let d = (side as f32 * 0.45).round().max(5.0);
    let ring = (side as f32 / 16.0).round().max(1.0);
    let (cx, cy, r) = (side as f32 - d / 2.0, d / 2.0, d / 2.0);
    for py in 0..side {
        for px in 0..side {
            let distance = (px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy);
            let at = (py * side + px) as usize;
            // Clear ring: fade the design out around the dot.
            let clear = (distance - r - ring + 0.5).clamp(0.0, 1.0);
            let alpha = ((pixels[at] >> 24) as f32 * clear).round() as u32;
            pixels[at] = (alpha << 24) | (pixels[at] & 0xFF_FFFF);
            let cover = (r - distance + 0.5).clamp(0.0, 1.0);
            if cover > 0.0 {
                pixels[at] = over(pixels[at], (((cover * 255.0).round() as u32) << 24) | BADGE);
            }
        }
    }
}

/// The application icon (window, launcher): the design in the source's
/// greys on a light rounded plate.
pub fn app_icon(side: u32) -> Vec<u32> {
    let side = side.clamp(8, 512);
    let mut plate = vec![0u32; (side * side) as usize];
    let mut alpha = vec![0u32; (side * side) as usize];
    if let Some(mut mask) = Canvas::new(&mut alpha, side, side) {
        mask.fill_rounded(Rect::new(0, 0, side as i32, side as i32), side as f32 * 0.22, Color::WHITE);
    }
    for (pixel, mask) in plate.iter_mut().zip(&alpha) {
        *pixel = ((mask & 0xFF) << 24) | PLATE;
    }
    let art = design(side, SOURCE_RAMP, 0.14);
    plate.iter().zip(&art).map(|(&under, &top)| over(under, top)).collect()
}

/// The window's icon: RGBA bytes, width, height.
pub fn window_icon() -> (Vec<u8>, u32, u32) {
    const SIDE: u32 = 64;
    let rgba = app_icon(SIDE)
        .iter()
        .flat_map(|pixel| [(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8, (pixel >> 24) as u8])
        .collect();
    (rgba, SIDE, SIDE)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `assets/reference/source-<side>.rgba`: `rsvg-convert -w <side>
    /// icon-source.svg` as raw RGBA (straight alpha), made once with
    /// `magick <png> RGBA:<file>`.
    fn reference(side: u32) -> Vec<[u8; 4]> {
        let path = format!("{}/assets/reference/source-{side}.rgba", env!("CARGO_MANIFEST_DIR"));
        std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}")).chunks(4).map(|p| [p[0], p[1], p[2], p[3]]).collect()
    }

    #[test]
    fn the_code_draws_the_source_design() {
        for side in [24, 48, 96] {
            let ours = design(side, SOURCE_RAMP, 0.0);
            let theirs = reference(side);
            assert_eq!(ours.len(), theirs.len());
            let (mut total, mut worst) = (0.0f64, 0u32);
            for (pixel, [r, g, b, a]) in ours.iter().zip(&theirs) {
                // Premultiplied, so a colour under no coverage does not count.
                let ours = [(pixel >> 16) & 0xFF, (pixel >> 8) & 0xFF, pixel & 0xFF].map(|c| c * (pixel >> 24) / 255);
                let theirs = [*r, *g, *b].map(|c| u32::from(c) * u32::from(*a) / 255);
                let alpha = (pixel >> 24).abs_diff(u32::from(*a));
                let diff = ours.iter().zip(&theirs).map(|(o, t)| o.abs_diff(*t)).max().unwrap_or(0).max(alpha);
                total += f64::from(diff);
                worst = worst.max(diff);
            }
            let mean = total / ours.len() as f64;
            assert!(mean < 3.0, "at {side} px the mean difference is {mean:.2}");
            assert!(worst < 90, "at {side} px one pixel differs by {worst}");
        }
    }

    #[test]
    fn the_tray_icon_is_transparent_around_and_marks_unread() {
        for side in [16, 22, 24, 32, 48] {
            for dark in [false, true] {
                let plain = tray_icon(side, false, dark);
                assert_eq!(plain.len(), (side * side) as usize);
                assert_eq!(plain[0] >> 24, 0, "a corner is transparent");
                // The middle is the gap inside the hash: mostly clear (it is
                // about two pixels wide at 16 px).
                assert!(plain[(side / 2 * side + side / 2) as usize] >> 24 < 0x80);
                assert!(plain.iter().filter(|p| *p >> 24 == 0xFF).count() > (side * side / 8) as usize, "solid bars at {side}");
                let marked = tray_icon(side, true, dark);
                let d = (side as f32 * 0.45).round().max(5.0) as u32;
                let dot = marked[(d / 2 * side + side - d / 2 - 1) as usize];
                assert_eq!(dot, 0xFF00_0000 | BADGE, "the dot sits top right at {side}");
            }
        }
    }

    #[test]
    fn the_ramp_stands_off_its_backdrop() {
        let luminance = |c: u32| 0.2126 * ((c >> 16) & 0xFF) as f32 + 0.7152 * ((c >> 8) & 0xFF) as f32 + 0.0722 * (c & 0xFF) as f32;
        // The panel here is #2c2c2c; a light panel is about #eeeeee.
        assert!(DARK_BACKDROP_RAMP.iter().all(|&c| luminance(c) - luminance(0x2C2C2C) >= 60.0));
        assert!(SOURCE_RAMP.iter().all(|&c| luminance(0xEEEEEE) - luminance(c) >= 40.0));
    }

    #[test]
    fn the_app_icon_has_a_plate() {
        let (rgba, w, h) = window_icon();
        assert_eq!(rgba.len(), (w * h * 4) as usize);
        assert_eq!(&rgba[(32 * 64 + 32) * 4..(32 * 64 + 32) * 4 + 4], &[0xF4, 0xF4, 0xF4, 0xFF], "the plate shows in the hash's gap");
        assert_eq!(rgba[3], 0, "rounded corners");
    }

    /// Writes samples as raw RGBA into `$CAUTE_ICON_SAMPLES` for looking at:
    /// `cargo test -p caute dump_icon_samples -- --ignored`.
    #[test]
    #[ignore]
    fn dump_icon_samples() {
        let Some(dir) = std::env::var_os("CAUTE_ICON_SAMPLES") else { return };
        let dir = std::path::PathBuf::from(dir);
        let write = |name: String, pixels: Vec<u32>| {
            let bytes: Vec<u8> = pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]).collect();
            std::fs::write(dir.join(name), bytes).unwrap();
        };
        for side in [16, 22, 24, 32, 48] {
            for (dark, unread) in [(false, false), (true, false), (false, true), (true, true)] {
                write(format!("tray-{side}-{}-{}.rgba", if dark { "dark" } else { "light" }, if unread { "unread" } else { "plain" }), tray_icon(side, unread, dark));
            }
        }
        for side in [48, 256] {
            write(format!("app-{side}.rgba"), app_icon(side));
        }
    }
}

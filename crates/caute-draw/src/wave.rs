//! A wavy line, for marking a piece of text.
//!
//! On an ordinary display it is a zigzag of whole pixels, three rows high,
//! so it stays crisp; smoothing a wave this small only makes a grey band.
//! On a dense display there is room for a round, smoothed wave.

use crate::canvas::Canvas;
use crate::geom::Rect;
use crate::theme::Color;

/// Physical pixels to one step of the wave, for text of this size.
fn step(text_px: f32) -> i32 {
    ((text_px / 14.0).round() as i32).max(1)
}

/// How many rows of pixels a wave under text of this size takes.
pub fn wave_height(text_px: f32) -> i32 {
    match step(text_px) {
        1 => 3,
        step => step * 3 + 1,
    }
}

/// Draws a wave from `x` over `length` pixels with its top at `y`. It
/// starts at the same place of its curve wherever it is drawn, so it moves
/// with its text.
pub fn draw_wave(canvas: &mut Canvas<'_>, x: i32, y: i32, length: i32, text_px: f32, color: Color) {
    let (height, step) = (wave_height(text_px), step(text_px));
    if length <= 0 || !canvas.is_visible(Rect::new(x, y, length, height)) {
        return;
    }
    if step == 1 {
        for column in 0..length {
            // Down two rows and up again: 0 1 2 1.
            let row = [0, 1, 2, 1][(column % 4) as usize];
            canvas.fill_rect(Rect::new(x + column, y + row, 1, 1), color);
        }
        return;
    }
    let (width, rows) = (length as usize, height as usize);
    let step = step as f32;
    let (middle, swing) = (height as f32 / 2.0, step);
    let turn = std::f32::consts::TAU / (step * 5.0);
    let mut coverage = vec![0u8; width * rows];
    for column in 0..width {
        let angle = (column as f32 + 0.5) * turn;
        let centre = middle - swing * angle.cos();
        // The line is as thick across its slope as on the level.
        let slope = swing * turn * angle.sin();
        let half = step / 2.0 * (1.0 + slope * slope).sqrt();
        for row in 0..rows {
            let top = row as f32;
            let covered = (top + 1.0).min(centre + half) - top.max(centre - half);
            coverage[row * width + column] = (covered.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    canvas.blend_mask(x, y, length as u32, height as u32, &coverage, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(text_px: f32, x: i32) -> Vec<String> {
        let mut pixels = vec![0u32; 24 * 9];
        let mut canvas = Canvas::new(&mut pixels, 24, 9).unwrap();
        draw_wave(&mut canvas, x, 1, 12, text_px, Color::WHITE);
        pixels.chunks(24).map(|row| row.iter().map(|pixel| if *pixel == 0 { '.' } else if *pixel == 0xFF_FFFF { '#' } else { '+' }).collect()).collect()
    }

    #[test]
    fn at_1x_it_is_whole_pixels() {
        let rows = drawn(14.0, 2);
        assert_eq!(rows[1], "..#...#...#.............");
        assert_eq!(rows[2], "...#.#.#.#.#.#..........");
        assert_eq!(rows[3], "....#...#...#...........");
        assert!(rows[0].chars().chain(rows[4].chars()).all(|pixel| pixel == '.'));
    }

    #[test]
    fn at_2x_it_is_smooth_and_within_its_height() {
        let rows = drawn(28.0, 0);
        assert_eq!(wave_height(28.0), 7);
        assert!(rows.iter().any(|row| row.contains('+')) && rows.iter().any(|row| row.contains('#')));
        assert!(rows[0].chars().chain(rows[8].chars()).all(|pixel| pixel == '.'));
        assert!(rows.iter().all(|row| row[12..].chars().all(|pixel| pixel == '.')), "no longer than asked");
        // Every column has the line somewhere.
        assert!((0..12).all(|column| rows.iter().any(|row| row.as_bytes()[column] != b'.')));
    }

    #[test]
    fn clipped_or_empty_waves_are_harmless() {
        let mut pixels = vec![0u32; 16];
        let mut canvas = Canvas::new(&mut pixels, 4, 4).unwrap();
        for (x, y, length) in [(-10, 0, 40), (0, 0, 0), (0, -2, 4), (100, 100, 9), (0, 3, -5)] {
            draw_wave(&mut canvas, x, y, length, 14.0, Color::WHITE);
            draw_wave(&mut canvas, x, y, length, 28.0, Color::WHITE);
        }
    }
}

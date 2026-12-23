// SPDX-License-Identifier: MIT
//! Image similarity for visual regression tests.
//!
//! Both images are turned into "ink" maps (0 = white, 1 = black; any color counts by its
//! darkest channel, so the metric tolerates wrong hues), resampled by area averaging to
//! the same small grid, and blurred (two 3x3 box passes), which forgives sub-pixel
//! offsets, anti-aliasing and font differences. The score is the normalized ink
//! difference `sum |a - b| / (sum a + sum b)`: 0 for identical images, 1 for drawings
//! that do not overlap at all.

use crate::png::Image;

/// Ink map of an image: `(255 - min(r, g, b)) / 255`, composited over white.
pub fn ink(img: &Image) -> Vec<f32> {
    img.data
        .chunks_exact(4)
        .map(|p| {
            let m = p[0].min(p[1]).min(p[2]) as f32;
            let a = p[3] as f32 / 255.0;
            (255.0 - m) / 255.0 * a
        })
        .collect()
}

/// Area-average resample of a `w` x `h` map to `gw` x `gh`.
pub fn resample(map: &[f32], w: usize, h: usize, gw: usize, gh: usize) -> Vec<f32> {
    let mut sum = vec![0f32; gw * gh];
    let mut cnt = vec![0u32; gw * gh];
    if w == 0 || h == 0 || gw == 0 || gh == 0 {
        return sum;
    }
    for y in 0..h {
        let gy = (y * gh / h).min(gh - 1);
        for x in 0..w {
            let gx = (x * gw / w).min(gw - 1);
            let v = map.get(y * w + x).copied().unwrap_or(0.0);
            if let (Some(s), Some(c)) = (sum.get_mut(gy * gw + gx), cnt.get_mut(gy * gw + gx)) {
                *s += v;
                *c += 1;
            }
        }
    }
    for (s, c) in sum.iter_mut().zip(&cnt) {
        if *c > 0 {
            *s /= *c as f32;
        }
    }
    sum
}

/// One 3x3 box blur pass (edges clamped).
pub fn blur(map: &[f32], w: usize, h: usize) -> Vec<f32> {
    let at = |x: isize, y: isize| -> f32 {
        let x = x.clamp(0, w as isize - 1) as usize;
        let y = y.clamp(0, h as isize - 1) as usize;
        map.get(y * w + x).copied().unwrap_or(0.0)
    };
    let mut out = vec![0f32; w * h];
    for y in 0..h as isize {
        for x in 0..w as isize {
            let mut s = 0.0;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    s += at(x + dx, y + dy);
                }
            }
            if let Some(o) = out.get_mut(y as usize * w + x as usize) {
                *o = s / 9.0;
            }
        }
    }
    out
}

/// The comparison grid for a `w` x `h` image: longer side `grid` (not larger than the
/// image).
pub fn grid_size(w: u32, h: u32, grid: u32) -> (usize, usize) {
    let m = w.max(h).max(1) as f64;
    let f = (grid as f64 / m).min(1.0);
    (
        ((w as f64 * f).round() as usize).max(1),
        ((h as f64 * f).round() as usize).max(1),
    )
}

/// Blurred ink map of `img` on a `gw` x `gh` grid.
pub fn signature(img: &Image, gw: usize, gh: usize) -> Vec<f32> {
    let m = resample(&ink(img), img.width as usize, img.height as usize, gw, gh);
    blur(&blur(&m, gw, gh), gw, gh)
}

/// Normalized ink difference of two signatures (see the module documentation).
pub fn signature_diff(a: &[f32], b: &[f32]) -> f64 {
    let (mut d, mut s) = (0f64, 0f64);
    for (x, y) in a.iter().zip(b) {
        d += (x - y).abs() as f64;
        s += (x + y) as f64;
    }
    if s <= 1e-9 {
        0.0
    } else {
        d / s
    }
}

/// Normalized ink difference of two images, compared on a grid whose longer side is
/// `grid` pixels (taken from `a`'s size; `b` is resampled to the same grid).
pub fn image_diff(a: &Image, b: &Image, grid: u32) -> f64 {
    let (gw, gh) = grid_size(a.width, a.height, grid);
    signature_diff(&signature(a, gw, gh), &signature(b, gw, gh))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_and_disjoint() {
        let mut a = Image::new(40, 40, [255, 255, 255, 255]);
        let mut b = a.clone();
        for y in 0..10 {
            for x in 0..10 {
                let i = (y * 40 + x) * 4;
                a.data[i..i + 3].copy_from_slice(&[0, 0, 0]);
                let j = ((y + 30) * 40 + x + 30) * 4;
                b.data[j..j + 3].copy_from_slice(&[200, 0, 0]);
            }
        }
        assert_eq!(image_diff(&a, &a, 20), 0.0);
        assert!(image_diff(&a, &b, 20) > 0.99);
        let white = Image::new(40, 40, [255, 255, 255, 255]);
        assert_eq!(image_diff(&white, &white, 20), 0.0);
        assert!((image_diff(&a, &white, 20) - 1.0).abs() < 1e-9);
    }
}

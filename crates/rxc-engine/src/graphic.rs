// SPDX-License-Identifier: MIT
// Ported from xcircuit src/graphic.c (new_graphic, gradient_field, addnewimage)
//! Graphic (image) elements: `graphic make <file>|gradient`.

use crate::{EResult, Engine, Handle};
use rxc_model::params::ExprEval;
use rxc_model::*;

/// Largest image file read (bytes).
pub const MAX_IMAGE_FILE: u64 = 256 << 20;
/// Largest image (pixels).
pub const MAX_IMAGE_PIXELS: u64 = 64 << 20;

/// Read one whitespace-delimited token of a PPM header, skipping `#` comments the way
/// `new_graphic` does (`fscanf(" %s")`, then `fgets` the rest of a comment line).
fn header_token<'a>(d: &'a [u8], pos: &mut usize) -> Option<&'a [u8]> {
    loop {
        while d.get(*pos).is_some_and(|c| c.is_ascii_whitespace()) {
            *pos += 1;
        }
        let start = *pos;
        while d.get(*pos).is_some_and(|c| !c.is_ascii_whitespace()) {
            *pos += 1;
        }
        let tok = d.get(start..*pos)?;
        if tok.is_empty() {
            return None;
        }
        if tok.first() != Some(&b'#') {
            return Some(tok);
        }
        // fgets(buf, 127, fg): the rest of the line, at most 126 characters
        let mut n = 0;
        while n < 126 {
            let Some(&c) = d.get(*pos) else { break };
            *pos += 1;
            n += 1;
            if c == b'\n' {
                break;
            }
        }
    }
}

/// `sscanf(tok, "%d")`
fn scan_int(tok: &[u8]) -> Option<i64> {
    let s = std::str::from_utf8(tok).ok()?;
    let b = s.as_bytes();
    let mut k = usize::from(matches!(b.first(), Some(b'+') | Some(b'-')));
    let start = k;
    while b.get(k).is_some_and(|c| c.is_ascii_digit()) {
        k += 1;
    }
    if k == start {
        return None;
    }
    s.get(..k)?.parse::<i64>().ok()
}

/// Decode a binary PPM (P6, maximum value 255) as `new_graphic` reads it: (width,
/// height, RGB bytes). Missing pixel data reads as black.
pub fn parse_ppm(d: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut pos = 0;
    let id = header_token(d, &mut pos)?;
    if !id.starts_with(b"P6") {
        return None;
    }
    let width = scan_int(header_token(d, &mut pos)?)?;
    if width <= 0 {
        return None;
    }
    let height = scan_int(header_token(d, &mut pos)?)?;
    if height <= 0 {
        return None;
    }
    let imax = scan_int(header_token(d, &mut pos)?)?;
    if imax != 255 {
        return None;
    }
    loop {
        let c = *d.get(pos)?;
        pos += 1;
        if c == b'\n' {
            break;
        } else if c == 0 {
            return None;
        }
    }
    let w = u32::try_from(width).ok()?;
    let h = u32::try_from(height).ok()?;
    if u64::from(w) * u64::from(h) > MAX_IMAGE_PIXELS {
        return None;
    }
    let n = (w as usize) * (h as usize) * 3;
    let mut rgb = d.get(pos..).unwrap_or(&[]).to_vec();
    rgb.resize(n, 0);
    Some((w, h, rgb))
}

impl Engine {
    /// Add a graphic of image `image` at `pos` to the current object (`NEW_GRAPHIC`,
    /// `calcbboxvalues`, `updatepagebounds`, `incr_changes`), then give it `scale`.
    fn add_graphic(
        &mut self,
        image: usize,
        pos: Point,
        scale: f32,
        ev: &mut dyn ExprEval,
    ) -> EResult<Handle> {
        if let Some(im) = self.doc.images.get_mut(image) {
            im.refcount += 1;
        }
        let g = Graphic {
            position: pos,
            rotation: 0.0,
            scale: 1.0,
            image,
        };
        let h = self.add_to_top(Element::new(DEFAULTCOLOR, Kind::Graphic(g)), ev)?;
        let obj = self.top_obj().ok_or("No current object")?;
        if let Some(i) = self.index_of(obj, h) {
            if let Some(Kind::Graphic(g)) = self
                .doc
                .obj_mut(obj)
                .and_then(|o| o.parts.get_mut(i))
                .map(|e| &mut e.kind)
            {
                g.scale = scale;
            }
        }
        self.calcbbox_top(ev);
        Ok(h)
    }

    /// `graphic make <file> {x y} <scale>` (`new_graphic`): a graphic of the binary PPM
    /// file `filename` (an image already loaded under that name is reused). Err: the
    /// file is not a readable P6 PPM (the C command fails without a message).
    pub fn graphic_make(
        &mut self,
        filename: &str,
        pos: Point,
        scale: f32,
        ev: &mut dyn ExprEval,
    ) -> EResult<Handle> {
        let found = self.doc.images.iter().position(|i| i.filename == filename);
        let image = match found {
            Some(i) => i,
            None => {
                let data = read_limited(filename).ok_or_else(String::new)?;
                let (width, height, rgb) = parse_ppm(&data).ok_or_else(String::new)?;
                self.doc.images.push(Image {
                    filename: filename.to_string(),
                    width,
                    height,
                    rgb: rgb.into(),
                    refcount: 0,
                });
                self.doc.images.len() - 1
            }
        };
        self.add_graphic(image, pos, scale, ev)
    }

    /// `graphic make gradient {x y} <scale> [c1 c2]` (`gradient_field`): a 100x100
    /// vertical gradient from color `c1` to color `c2`, named "gradientNN".
    pub fn graphic_gradient(
        &mut self,
        pos: Point,
        c1: i32,
        c2: i32,
        scale: f32,
        ev: &mut dyn ExprEval,
    ) -> EResult<Handle> {
        let ncolors = self.doc.colors.len() as i32;
        let fix = |c: i32| -> i32 {
            let c = if c < 0 { 0 } else { c };
            if c >= ncolors {
                1
            } else {
                c
            }
        };
        let (c1, c2) = (fix(c1), fix(c2));
        let mut y = 0i64;
        for im in &self.doc.images {
            if let Some(rest) = im.filename.strip_prefix("gradient") {
                // sscanf("%2d")
                let digits: String = rest.chars().take(2).collect();
                if let Some(x) = scan_int(digits.as_bytes()) {
                    if x >= y {
                        y = x + 1;
                    }
                }
            }
        }
        let name = format!("gradient{y:02}");
        let col = |c: i32| -> (i32, i32, i32) {
            self.doc
                .colors
                .get(usize::try_from(c).unwrap_or(0))
                .map(|e| {
                    (
                        i32::from(e.red >> 8),
                        i32::from(e.green >> 8),
                        i32::from(e.blue >> 8),
                    )
                })
                .unwrap_or((0, 0, 0))
        };
        let (r, g, b) = col(c1);
        let (r2, g2, b2) = col(c2);
        let (rd, gd, bd) = (r2 - r, g2 - g, b2 - b);
        let (width, height) = (100u32, 100u32);
        let mut rgb = Vec::with_capacity((width * height * 3) as usize);
        let hm = height as i32 - 1;
        for yy in 0..height as i32 {
            for _ in 0..width {
                // xcImagePutPixel stores u_char values
                rgb.push((r + (yy * rd) / hm) as u8);
                rgb.push((g + (yy * gd) / hm) as u8);
                rgb.push((b + (yy * bd) / hm) as u8);
            }
        }
        self.doc.images.push(Image {
            filename: name,
            width,
            height,
            rgb: rgb.into(),
            refcount: 0,
        });
        let image = self.doc.images.len() - 1;
        self.add_graphic(image, pos, scale, ev)
    }
}

/// Read a file of at most [`MAX_IMAGE_FILE`] bytes.
#[cfg(not(target_arch = "wasm32"))]
fn read_limited(name: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    let f = std::fs::File::open(name).ok()?;
    let mut v = Vec::new();
    f.take(MAX_IMAGE_FILE).read_to_end(&mut v).ok()?;
    Some(v)
}

#[cfg(target_arch = "wasm32")]
fn read_limited(_name: &str) -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ppm_headers() {
        let mut f = b"P6\n# comment\n2 1\n255\n".to_vec();
        f.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
        assert_eq!(parse_ppm(&f), Some((2, 1, vec![1, 2, 3, 4, 5, 6])));
        // short data reads as black
        assert_eq!(parse_ppm(b"P6 1 1 255\n\x09"), Some((1, 1, vec![9, 0, 0])));
        assert_eq!(parse_ppm(b"P3 1 1 255\n"), None);
        assert_eq!(parse_ppm(b"P6 0 1 255\n"), None);
        assert_eq!(parse_ppm(b"P6 1 1 65535\n"), None);
        assert_eq!(parse_ppm(b"P6 1 1 255 \x00"), None);
        assert_eq!(parse_ppm(b"P6 100000 100000 255\n"), None);
        assert_eq!(parse_ppm(b""), None);
    }

    #[test]
    fn ppm_fuzz_never_panics() {
        let mut seed = 0x2545_f491_u32;
        for _ in 0..2000 {
            let mut v = b"P6 3 2 255\n".to_vec();
            let n = (seed % 40) as usize;
            for _ in 0..n {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let k = (seed as usize) % (v.len() + 1);
                v.insert(k, seed as u8);
            }
            let _ = parse_ppm(&v);
        }
    }
}

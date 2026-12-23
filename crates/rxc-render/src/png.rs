// SPDX-License-Identifier: MIT
//! RGBA8 images and PNG encoding/decoding (8-bit gray/RGB/RGBA/palette, non-interlaced).

use crate::zlib;

/// Largest image the renderer and the in-memory decoder produce (pixels per side).
pub const MAX_DIM: u32 = 8192;
/// Largest image header the streaming decoder accepts (pixels per side).
const MAX_DECODE_DIM: u32 = 1 << 17;

/// An RGBA8 image, rows top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes.
    pub data: Vec<u8>,
}

impl Image {
    /// A `width` x `height` image filled with `rgba`; sizes are clamped to [`MAX_DIM`].
    pub fn new(width: u32, height: u32, rgba: [u8; 4]) -> Image {
        let (w, h) = (width.min(MAX_DIM), height.min(MAX_DIM));
        let n = w as usize * h as usize;
        let mut data = Vec::with_capacity(n * 4);
        for _ in 0..n {
            data.extend_from_slice(&rgba);
        }
        Image {
            width: w,
            height: h,
            data,
        }
    }

    /// Pixel at (x, y), or `None` outside the image.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = (y as usize * self.width as usize + x as usize) * 4;
        let s = self.data.get(i..i + 4)?;
        Some([s[0], s[1], s[2], s[3]])
    }
}

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        t[n] = c;
        n += 1;
    }
    t
};

fn crc32(parts: &[&[u8]]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for p in parts {
        for &b in *p {
            c = CRC_TABLE[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8);
        }
    }
    c ^ 0xffff_ffff
}

fn chunk(out: &mut Vec<u8>, ty: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(ty);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(&[ty, data]).to_be_bytes());
}

/// Encode as an RGBA8 PNG (filter: Paeth on every row except the first, Sub there).
pub fn encode_png(img: &Image) -> Vec<u8> {
    let w = img.width as usize;
    let h = img.height as usize;
    let stride = w * 4;
    let mut raw = Vec::with_capacity((stride + 1) * h);
    for y in 0..h {
        let row = img.data.get(y * stride..(y + 1) * stride).unwrap_or(&[]);
        let prev = if y > 0 {
            img.data.get((y - 1) * stride..y * stride)
        } else {
            None
        };
        if row.len() != stride {
            raw.push(0);
            raw.extend(std::iter::repeat_n(0u8, stride));
            continue;
        }
        match prev {
            None => {
                raw.push(1);
                for i in 0..stride {
                    let a = if i >= 4 { row[i - 4] } else { 0 };
                    raw.push(row[i].wrapping_sub(a));
                }
            }
            Some(prev) => {
                raw.push(4);
                for i in 0..stride {
                    let a = if i >= 4 { row[i - 4] } else { 0 };
                    let b = prev.get(i).copied().unwrap_or(0);
                    let c = if i >= 4 {
                        prev.get(i - 4).copied().unwrap_or(0)
                    } else {
                        0
                    };
                    raw.push(row[i].wrapping_sub(paeth(a, b, c)));
                }
            }
        }
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&img.width.to_be_bytes());
    ihdr.extend_from_slice(&img.height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &zlib::zlib_compress(&raw));
    chunk(&mut out, b"IEND", &[]);
    out
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i16 + b as i16 - c as i16;
    let pa = (p - a as i16).abs();
    let pb = (p - b as i16).abs();
    let pc = (p - c as i16).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// PNG header facts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PngInfo {
    pub width: u32,
    pub height: u32,
    pub color_type: u8,
}

struct Parsed {
    info: PngInfo,
    channels: usize,
    palette: Vec<[u8; 4]>,
    idat: Vec<u8>,
}

fn parse(bytes: &[u8]) -> Result<Parsed, String> {
    if bytes.get(..8) != Some(b"\x89PNG\r\n\x1a\n".as_slice()) {
        return Err("png: bad signature".into());
    }
    let mut pos = 8;
    let mut info: Option<PngInfo> = None;
    let mut palette: Vec<[u8; 4]> = Vec::new();
    let mut idat = Vec::new();
    loop {
        let Some(len) = bytes.get(pos..pos + 4) else {
            return Err("png: truncated".into());
        };
        let len = u32::from_be_bytes([len[0], len[1], len[2], len[3]]) as usize;
        let ty = bytes.get(pos + 4..pos + 8).ok_or("png: truncated")?;
        let data = bytes
            .get(pos + 8..(pos + 8).saturating_add(len))
            .ok_or("png: truncated chunk")?;
        match ty {
            b"IHDR" => {
                if data.len() < 13 {
                    return Err("png: short IHDR".into());
                }
                let w = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
                let h = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
                let (depth, ct, interlace) = (data[8], data[9], data[12]);
                if depth != 8 {
                    return Err(format!("png: unsupported bit depth {depth}"));
                }
                if interlace != 0 {
                    return Err("png: interlaced images are not supported".into());
                }
                if !matches!(ct, 0 | 2 | 3 | 4 | 6) {
                    return Err(format!("png: bad color type {ct}"));
                }
                if w == 0 || h == 0 || w > MAX_DECODE_DIM || h > MAX_DECODE_DIM {
                    return Err(format!("png: unsupported size {w}x{h}"));
                }
                info = Some(PngInfo {
                    width: w,
                    height: h,
                    color_type: ct,
                });
            }
            b"PLTE" => {
                palette = data
                    .chunks_exact(3)
                    .map(|c| [c[0], c[1], c[2], 255])
                    .collect();
            }
            b"tRNS" => {
                for (p, &a) in palette.iter_mut().zip(data) {
                    p[3] = a;
                }
            }
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        pos = pos.saturating_add(12).saturating_add(len);
    }
    let info = info.ok_or("png: no IHDR")?;
    let channels = match info.color_type {
        0 | 3 => 1,
        4 => 2,
        2 => 3,
        _ => 4,
    };
    if info.color_type == 3 && palette.is_empty() {
        return Err("png: palette image without PLTE".into());
    }
    Ok(Parsed {
        info,
        channels,
        palette,
        idat,
    })
}

/// Header of a PNG file.
pub fn png_info(bytes: &[u8]) -> Result<PngInfo, String> {
    parse(bytes).map(|p| p.info)
}

/// Receiver of decoded rows: `(y, rgba)`.
pub type RowSink<'a> = dyn FnMut(u32, &[u8]) -> Result<(), String> + 'a;

/// Decode a PNG row by row; `row(y, rgba)` gets each row as RGBA8.
pub fn decode_png_rows(bytes: &[u8], row: &mut RowSink<'_>) -> Result<PngInfo, String> {
    let p = parse(bytes)?;
    let bpp = p.channels;
    let stride = p.info.width as usize * bpp;
    let total = (stride + 1)
        .checked_mul(p.info.height as usize)
        .ok_or("png: too large")?;
    let mut prev = vec![0u8; stride];
    let mut cur: Vec<u8> = Vec::with_capacity(stride + 1);
    let mut rgba = vec![0u8; p.info.width as usize * 4];
    let mut y: u32 = 0;
    let height = p.info.height;
    let mut feed = |data: &[u8]| -> Result<(), String> {
        let mut d = data;
        while !d.is_empty() {
            let take = (stride + 1 - cur.len()).min(d.len());
            cur.extend_from_slice(&d[..take]);
            d = &d[take..];
            if cur.len() == stride + 1 {
                if y >= height {
                    return Err("png: too much image data".into());
                }
                let filter = cur[0];
                let line = &mut cur[1..];
                unfilter(filter, line, &prev, bpp)?;
                to_rgba(line, &mut rgba, p.info.color_type, &p.palette);
                row(y, &rgba)?;
                prev.copy_from_slice(line);
                cur.clear();
                y += 1;
            }
        }
        Ok(())
    };
    zlib::zlib_inflate_stream(&p.idat, total, &mut feed)?;
    if y != height {
        return Err("png: missing image data".into());
    }
    Ok(p.info)
}

fn unfilter(filter: u8, line: &mut [u8], prev: &[u8], bpp: usize) -> Result<(), String> {
    let n = line.len().min(prev.len());
    match filter {
        0 => {}
        1 => {
            for i in bpp..n {
                line[i] = line[i].wrapping_add(line[i - bpp]);
            }
        }
        2 => {
            for i in 0..n {
                line[i] = line[i].wrapping_add(prev[i]);
            }
        }
        3 => {
            for i in 0..n {
                let a = if i >= bpp { line[i - bpp] as u16 } else { 0 };
                line[i] = line[i].wrapping_add(((a + prev[i] as u16) / 2) as u8);
            }
        }
        4 => {
            for i in 0..n {
                let (a, c) = if i >= bpp {
                    (line[i - bpp], prev[i - bpp])
                } else {
                    (0, 0)
                };
                line[i] = line[i].wrapping_add(paeth(a, prev[i], c));
            }
        }
        _ => return Err(format!("png: bad filter {filter}")),
    }
    Ok(())
}

fn to_rgba(line: &[u8], out: &mut [u8], ct: u8, palette: &[[u8; 4]]) {
    if ct == 6 && line.len() == out.len() {
        out.copy_from_slice(line);
        return;
    }
    if ct == 2 {
        for (o, s) in out.chunks_exact_mut(4).zip(line.chunks_exact(3)) {
            o[..3].copy_from_slice(s);
            o[3] = 255;
        }
        return;
    }
    for (i, o) in out.chunks_exact_mut(4).enumerate() {
        let px: [u8; 4] = match ct {
            0 => {
                let g = line.get(i).copied().unwrap_or(0);
                [g, g, g, 255]
            }
            3 => {
                let k = line.get(i).copied().unwrap_or(0) as usize;
                palette.get(k).copied().unwrap_or([0, 0, 0, 255])
            }
            4 => {
                let g = line.get(2 * i).copied().unwrap_or(0);
                [g, g, g, line.get(2 * i + 1).copied().unwrap_or(255)]
            }
            2 => match line.get(3 * i..3 * i + 3) {
                Some(s) => [s[0], s[1], s[2], 255],
                None => [0, 0, 0, 255],
            },
            _ => match line.get(4 * i..4 * i + 4) {
                Some(s) => [s[0], s[1], s[2], s[3]],
                None => [0, 0, 0, 255],
            },
        };
        o.copy_from_slice(&px);
    }
}

/// Decode a PNG into an RGBA8 [`Image`] (at most [`MAX_DIM`] pixels per side).
pub fn decode_png(bytes: &[u8]) -> Result<Image, String> {
    let info = png_info(bytes)?;
    if info.width > MAX_DIM || info.height > MAX_DIM {
        return Err(format!(
            "png: {}x{} exceeds the {MAX_DIM} pixel limit",
            info.width, info.height
        ));
    }
    let mut out = Image::new(info.width, info.height, [0, 0, 0, 0]);
    let stride = info.width as usize * 4;
    decode_png_rows(bytes, &mut |y, row| {
        let start = y as usize * stride;
        if let Some(d) = out.data.get_mut(start..start + stride) {
            d.copy_from_slice(row);
        }
        Ok(())
    })?;
    Ok(out)
}

/// Decode a PNG reduced by the integer `factor` (box filter: each output pixel averages a
/// `factor` x `factor` block, composited over white). Output size is
/// `ceil(width / factor)` x `ceil(height / factor)`, which must not exceed [`MAX_DIM`].
pub fn decode_png_reduced(bytes: &[u8], factor: u32) -> Result<Image, String> {
    let info = png_info(bytes)?;
    let f = factor.max(1);
    let ow = info.width.div_ceil(f);
    let oh = info.height.div_ceil(f);
    if ow > MAX_DIM || oh > MAX_DIM {
        return Err(format!("png: {ow}x{oh} exceeds the {MAX_DIM} pixel limit"));
    }
    let mut out = Image::new(ow, oh, [255, 255, 255, 255]);
    let mut acc = vec![[0u32; 4]; ow as usize];
    let w = info.width;
    let h = info.height;
    let flush = |oy: u32, acc: &mut [[u32; 4]], rows: u32, out: &mut Image| {
        for (ox, a) in acc.iter_mut().enumerate() {
            let cols = (w - ox as u32 * f).min(f);
            let n = (cols * rows).max(1);
            let px = [a[0] / n, a[1] / n, a[2] / n, 255];
            let i = (oy as usize * ow as usize + ox) * 4;
            if let Some(d) = out.data.get_mut(i..i + 4) {
                for (k, v) in px.iter().enumerate() {
                    d[k] = *v as u8;
                }
            }
            *a = [0; 4];
        }
    };
    decode_png_rows(bytes, &mut |y, row| {
        for (x, px) in row.chunks_exact(4).enumerate() {
            let a = px[3] as u32;
            if let Some(s) = acc.get_mut(x / f as usize) {
                if a == 255 {
                    s[0] += px[0] as u32;
                    s[1] += px[1] as u32;
                    s[2] += px[2] as u32;
                } else {
                    for k in 0..3 {
                        // over white
                        s[k] += (px[k] as u32 * a + 255 * (255 - a)) / 255;
                    }
                }
            }
        }
        if (y + 1) % f == 0 || y + 1 == h {
            let rows = y % f + 1;
            flush(y / f, &mut acc, rows, &mut out);
        }
        Ok(())
    })?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let mut img = Image::new(37, 21, [255, 255, 255, 255]);
        for (i, b) in img.data.iter_mut().enumerate() {
            *b = (i * 7 % 256) as u8;
        }
        let png = encode_png(&img);
        assert_eq!(decode_png(&png).ok(), Some(img.clone()));
        let r = decode_png_reduced(&png, 4);
        assert_eq!(r.map(|i| (i.width, i.height)).ok(), Some((10, 6)));
        for n in 0..png.len() {
            let _ = decode_png(&png[..n]);
        }
        let mut bad = png.clone();
        for i in (8..bad.len()).step_by(13) {
            bad[i] ^= 0x55;
            let _ = decode_png(&bad);
        }
    }
}

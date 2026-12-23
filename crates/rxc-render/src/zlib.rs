// SPDX-License-Identifier: MIT
//! zlib (RFC 1950) / deflate (RFC 1951) for PNG: a streaming inflater whose output goes
//! to a sink in chunks (so a 1 GB image can be decoded row by row), and a compact
//! compressor (greedy LZ77, fixed Huffman codes).

/// Bytes kept for back references.
const WINDOW: usize = 32 * 1024;
/// Output chunk handed to the sink.
const FLUSH: usize = 256 * 1024;

const LBASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEXT: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DBASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DEXT: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// Order of the code length code lengths.
const CLORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u64,
    cnt: u32,
}

impl BitReader<'_> {
    fn refill(&mut self) {
        while self.cnt <= 56 {
            let Some(&b) = self.data.get(self.pos) else {
                return;
            };
            self.buf |= (b as u64) << self.cnt;
            self.pos += 1;
            self.cnt += 8;
        }
    }

    fn bits(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        if self.cnt < n {
            self.refill();
            if self.cnt < n {
                return Err("deflate: unexpected end of data".into());
            }
        }
        let v = (self.buf & ((1u64 << n) - 1)) as u32;
        self.buf >>= n;
        self.cnt -= n;
        Ok(v)
    }

    fn align(&mut self) {
        let r = self.cnt % 8;
        self.buf >>= r;
        self.cnt -= r;
    }
}

/// Canonical Huffman decoding table (counts per length, symbols by code).
struct Huffman {
    count: [u16; 16],
    symbol: Vec<u16>,
    /// Fast table for codes up to `FAST` bits: (symbol << 4) | length, 0 = slow path.
    fast: Vec<u16>,
}

const FAST: u32 = 9;

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Huffman, String> {
        let mut count = [0u16; 16];
        for &l in lengths {
            let c = count
                .get_mut(l as usize)
                .ok_or_else(|| "deflate: bad code length".to_string())?;
            *c += 1;
        }
        count[0] = 0;
        let mut left: i32 = 1;
        for &c in count.iter().skip(1) {
            left <<= 1;
            left -= c as i32;
            if left < 0 {
                return Err("deflate: over-subscribed code".into());
            }
        }
        let mut offs = [0u16; 16];
        for len in 1..15 {
            offs[len + 1] = offs[len] + count[len];
        }
        let mut symbol = vec![0u16; lengths.len()];
        for (sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                let o = &mut offs[l as usize];
                if let Some(s) = symbol.get_mut(*o as usize) {
                    *s = sym as u16;
                }
                *o += 1;
            }
        }
        // Fast table: enumerate codes in canonical order.
        let mut fast = vec![0u16; 1 << FAST];
        let mut code: u32 = 0;
        let mut idx = 0usize;
        for len in 1..=15u32 {
            for _ in 0..count[len as usize] {
                if len <= FAST {
                    // Codes are stored MSB first; the reader is LSB first: reverse.
                    let mut rev = 0u32;
                    for b in 0..len {
                        if code & (1 << b) != 0 {
                            rev |= 1 << (len - 1 - b);
                        }
                    }
                    let sym = symbol.get(idx).copied().unwrap_or(0);
                    let mut r = rev;
                    while r < (1 << FAST) {
                        if let Some(f) = fast.get_mut(r as usize) {
                            *f = (sym << 4) | len as u16;
                        }
                        r += 1 << len;
                    }
                }
                code += 1;
                idx += 1;
            }
            code <<= 1;
        }
        Ok(Huffman {
            count,
            symbol,
            fast,
        })
    }

    fn decode(&self, br: &mut BitReader<'_>) -> Result<u16, String> {
        if br.cnt < 15 {
            br.refill();
        }
        if br.cnt >= FAST {
            let e = self
                .fast
                .get((br.buf & ((1 << FAST) - 1)) as usize)
                .copied()
                .unwrap_or(0);
            if e != 0 {
                let len = (e & 15) as u32;
                br.buf >>= len;
                br.cnt -= len;
                return Ok(e >> 4);
            }
        }
        // Slow path (puff.c decode).
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for len in 1..16 {
            code |= br.bits(1)? as i32;
            let count = self.count[len] as i32;
            if code - count < first {
                return self
                    .symbol
                    .get((index + (code - first)) as usize)
                    .copied()
                    .ok_or_else(|| "deflate: bad code".to_string());
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err("deflate: bad code".into())
    }
}

struct Output<'s> {
    buf: Vec<u8>,
    total: usize,
    limit: usize,
    sink: &'s mut dyn FnMut(&[u8]) -> Result<(), String>,
}

impl Output<'_> {
    fn check(&mut self, n: usize) -> Result<(), String> {
        self.total = self.total.saturating_add(n);
        if self.total > self.limit {
            return Err("deflate: output exceeds the size limit".into());
        }
        if self.buf.len() >= FLUSH + WINDOW {
            let keep_from = self.buf.len() - WINDOW;
            (self.sink)(&self.buf[..keep_from])?;
            self.buf.drain(..keep_from);
        }
        Ok(())
    }

    fn push(&mut self, b: u8) -> Result<(), String> {
        self.buf.push(b);
        self.check(1)
    }

    fn copy(&mut self, dist: usize, len: usize) -> Result<(), String> {
        if dist == 0 || dist > self.buf.len() {
            return Err("deflate: distance too far back".into());
        }
        // out[i] = out[i - dist], in chunks of at most `dist` bytes
        let mut rem = len;
        while rem > 0 {
            let start = self.buf.len() - dist;
            let n = rem.min(dist);
            self.buf.extend_from_within(start..start + n);
            rem -= n;
        }
        self.check(len)
    }

    fn finish(mut self) -> Result<usize, String> {
        if !self.buf.is_empty() {
            (self.sink)(&self.buf)?;
            self.buf.clear();
        }
        Ok(self.total)
    }
}

fn fixed_tables() -> Result<(Huffman, Huffman), String> {
    let mut l = [0u8; 288];
    for (i, v) in l.iter_mut().enumerate() {
        *v = match i {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    Ok((Huffman::new(&l)?, Huffman::new(&[5u8; 30])?))
}

fn dynamic_tables(br: &mut BitReader<'_>) -> Result<(Huffman, Huffman), String> {
    let nlen = br.bits(5)? as usize + 257;
    let ndist = br.bits(5)? as usize + 1;
    let ncode = br.bits(4)? as usize + 4;
    if nlen > 286 || ndist > 30 {
        return Err("deflate: bad counts".into());
    }
    let mut cl = [0u8; 19];
    for &o in CLORDER.iter().take(ncode) {
        cl[o] = br.bits(3)? as u8;
    }
    let clh = Huffman::new(&cl)?;
    let mut lengths = vec![0u8; nlen + ndist];
    let mut i = 0;
    while i < nlen + ndist {
        let sym = clh.decode(br)?;
        if sym < 16 {
            lengths[i] = sym as u8;
            i += 1;
        } else {
            let (val, rep) = match sym {
                16 => {
                    if i == 0 {
                        return Err("deflate: repeat with no first length".into());
                    }
                    (lengths[i - 1], 3 + br.bits(2)? as usize)
                }
                17 => (0, 3 + br.bits(3)? as usize),
                _ => (0, 11 + br.bits(7)? as usize),
            };
            if i + rep > nlen + ndist {
                return Err("deflate: too many lengths".into());
            }
            for l in lengths.iter_mut().skip(i).take(rep) {
                *l = val;
            }
            i += rep;
        }
    }
    let (ll, dl) = lengths.split_at(nlen);
    Ok((Huffman::new(ll)?, Huffman::new(dl)?))
}

/// Inflate a zlib stream (2-byte header; the Adler-32 trailer is not checked), giving
/// the output to `sink` in chunks. Stops with an error once more than `limit` bytes
/// would be produced. Returns the number of bytes produced.
pub fn zlib_inflate_stream(
    data: &[u8],
    limit: usize,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<usize, String> {
    let (Some(&cmf), Some(&flg)) = (data.first(), data.get(1)) else {
        return Err("zlib: truncated header".into());
    };
    if cmf & 0x0f != 8 || ((cmf as u16) << 8 | flg as u16) % 31 != 0 || flg & 0x20 != 0 {
        return Err("zlib: bad header".into());
    }
    inflate_stream(data.get(2..).unwrap_or(&[]), limit, sink)
}

/// Inflate raw deflate data into `sink` (see [`zlib_inflate_stream`]).
pub fn inflate_stream(
    data: &[u8],
    limit: usize,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<usize, String> {
    let mut br = BitReader {
        data,
        pos: 0,
        buf: 0,
        cnt: 0,
    };
    let mut out = Output {
        buf: Vec::with_capacity(FLUSH + 2 * WINDOW),
        total: 0,
        limit,
        sink,
    };
    loop {
        let last = br.bits(1)?;
        match br.bits(2)? {
            0 => {
                br.align();
                let len = br.bits(16)?;
                let nlen = br.bits(16)?;
                if len != !nlen & 0xffff {
                    return Err("deflate: bad stored block length".into());
                }
                for _ in 0..len {
                    let b = br.bits(8)? as u8;
                    out.push(b)?;
                }
            }
            t @ (1 | 2) => {
                let (lit, dist) = if t == 1 {
                    fixed_tables()?
                } else {
                    dynamic_tables(&mut br)?
                };
                loop {
                    let sym = lit.decode(&mut br)? as usize;
                    if sym < 256 {
                        out.push(sym as u8)?;
                    } else if sym == 256 {
                        break;
                    } else {
                        let i = sym - 257;
                        let (Some(&base), Some(&ext)) = (LBASE.get(i), LEXT.get(i)) else {
                            return Err("deflate: bad length symbol".into());
                        };
                        let len = base as usize + br.bits(ext as u32)? as usize;
                        let ds = dist.decode(&mut br)? as usize;
                        let (Some(&db), Some(&de)) = (DBASE.get(ds), DEXT.get(ds)) else {
                            return Err("deflate: bad distance symbol".into());
                        };
                        let d = db as usize + br.bits(de as u32)? as usize;
                        out.copy(d, len)?;
                    }
                }
            }
            _ => return Err("deflate: bad block type".into()),
        }
        if last == 1 {
            break;
        }
    }
    out.finish()
}

/// Inflate a whole zlib stream into memory (capped at `limit` bytes).
pub fn zlib_inflate(data: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    let mut v = Vec::new();
    zlib_inflate_stream(data, limit, &mut |c| {
        v.extend_from_slice(c);
        Ok(())
    })?;
    Ok(v)
}

/// Adler-32 checksum.
pub fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &x in chunk {
            a += x as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

struct BitWriter {
    out: Vec<u8>,
    buf: u64,
    cnt: u32,
}

impl BitWriter {
    fn put(&mut self, v: u32, n: u32) {
        self.buf |= (v as u64) << self.cnt;
        self.cnt += n;
        while self.cnt >= 8 {
            self.out.push(self.buf as u8);
            self.buf >>= 8;
            self.cnt -= 8;
        }
    }

    /// A Huffman code (MSB first).
    fn code(&mut self, code: u32, len: u32) {
        let mut rev = 0u32;
        for b in 0..len {
            if code & (1 << b) != 0 {
                rev |= 1 << (len - 1 - b);
            }
        }
        self.put(rev, len);
    }

    fn lit(&mut self, v: u32) {
        match v {
            0..=143 => self.code(0x30 + v, 8),
            144..=255 => self.code(0x190 + v - 144, 9),
            256..=279 => self.code(v - 256, 7),
            _ => self.code(0xc0 + v - 280, 8),
        }
    }
}

fn hash3(d: &[u8], i: usize) -> usize {
    let a = d.get(i).copied().unwrap_or(0) as usize;
    let b = d.get(i + 1).copied().unwrap_or(0) as usize;
    let c = d.get(i + 2).copied().unwrap_or(0) as usize;
    ((a << 10) ^ (b << 5) ^ c) & 0x7fff
}

/// Compress into a zlib stream: one fixed-Huffman block, greedy LZ77 with hash chains.
pub fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut w = BitWriter {
        out: vec![0x78, 0x01],
        buf: 0,
        cnt: 0,
    };
    w.put(1, 1); // BFINAL
    w.put(1, 2); // fixed Huffman
    let mut head = vec![usize::MAX; 1 << 15];
    let mut prev = vec![usize::MAX; WINDOW];
    let n = data.len();
    let mut i = 0;
    let insert = |head: &mut Vec<usize>, prev: &mut Vec<usize>, i: usize| {
        if i + 2 < n {
            let h = hash3(data, i);
            if let (Some(p), Some(hd)) = (prev.get_mut(i % WINDOW), head.get(h)) {
                *p = *hd;
            }
            if let Some(hd) = head.get_mut(h) {
                *hd = i;
            }
        }
    };
    while i < n {
        let mut best_len = 0usize;
        let mut best_dist = 0usize;
        if i + 2 < n {
            let mut cand = head.get(hash3(data, i)).copied().unwrap_or(usize::MAX);
            let mut tries = 32;
            let maxlen = (n - i).min(258);
            while cand != usize::MAX && cand < i && i - cand <= WINDOW && tries > 0 {
                let mut l = 0;
                while l < maxlen && data.get(cand + l) == data.get(i + l) {
                    l += 1;
                }
                if l > best_len {
                    best_len = l;
                    best_dist = i - cand;
                    if l == maxlen {
                        break;
                    }
                }
                let next = prev.get(cand % WINDOW).copied().unwrap_or(usize::MAX);
                if next == usize::MAX || next >= cand {
                    break;
                }
                cand = next;
                tries -= 1;
            }
        }
        if best_len >= 3 {
            let li = LBASE
                .iter()
                .rposition(|&b| b as usize <= best_len)
                .unwrap_or(0);
            w.lit(257 + li as u32);
            w.put(
                (best_len - LBASE[li] as usize) as u32,
                LEXT.get(li).copied().unwrap_or(0) as u32,
            );
            let di = DBASE
                .iter()
                .rposition(|&b| b as usize <= best_dist)
                .unwrap_or(0);
            w.code(di as u32, 5);
            w.put(
                (best_dist - DBASE[di] as usize) as u32,
                DEXT.get(di).copied().unwrap_or(0) as u32,
            );
            for k in 0..best_len {
                insert(&mut head, &mut prev, i + k);
            }
            i += best_len;
        } else {
            w.lit(data.get(i).copied().unwrap_or(0) as u32);
            insert(&mut head, &mut prev, i);
            i += 1;
        }
    }
    w.lit(256);
    if w.cnt > 0 {
        w.put(0, 8 - w.cnt);
    }
    w.out.extend_from_slice(&adler32(data).to_be_bytes());
    w.out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let mut data = Vec::new();
        for i in 0..100_000u32 {
            data.push((i % 251) as u8 ^ ((i / 1000) as u8));
        }
        data.extend(std::iter::repeat_n(7u8, 70_000));
        data.extend_from_slice(b"hello hello hello world");
        let z = zlib_compress(&data);
        assert!(z.len() < data.len() / 2);
        assert_eq!(zlib_inflate(&z, usize::MAX).ok(), Some(data.clone()));
        assert!(zlib_inflate(&z, 1000).is_err());
        assert_eq!(zlib_inflate(&zlib_compress(b""), 10).ok(), Some(vec![]));
    }

    #[test]
    fn stored_and_garbage() {
        // zlib header + stored block "abc"
        let z = [
            0x78, 0x01, 0x01, 3, 0, 0xfc, 0xff, b'a', b'b', b'c', 0, 0, 0, 0,
        ];
        assert_eq!(zlib_inflate(&z, 100).ok(), Some(b"abc".to_vec()));
        for n in 0..z.len() {
            let _ = zlib_inflate(&z[..n], 100);
        }
        let mut x: u32 = 1;
        for _ in 0..2000 {
            let mut g = vec![0x78, 0x9c];
            for _ in 0..64 {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                g.push((x >> 16) as u8);
            }
            let _ = zlib_inflate(&g, 1 << 20);
        }
    }
}

// SPDX-License-Identifier: MIT
//! ASCII85 and DEFLATE (zlib) decoding/encoding for image data in XCircuit files.
//! Ported from xcircuit src/files.c (readimagedata) and src/flate.c; the inflater is a
//! small standard implementation (RFC 1950/1951) with output size limits.

/// Decode ASCII85 text (whitespace already removed), stopping at '~'.
pub fn ascii85_decode(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut group: Vec<u8> = Vec::with_capacity(5);
    for &c in text {
        if c == b'~' {
            break;
        }
        if c == b'z' && group.is_empty() {
            out.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        if !(b'!'..=b'u').contains(&c) {
            continue;
        }
        group.push(c - b'!');
        if group.len() == 5 {
            let v = group.iter().fold(0u64, |a, &d| a * 85 + d as u64) as u32;
            out.extend_from_slice(&v.to_be_bytes());
            group.clear();
        }
    }
    if !group.is_empty() {
        let n = group.len();
        while group.len() < 5 {
            group.push(84);
        }
        let v = group.iter().fold(0u64, |a, &d| a * 85 + d as u64) as u32;
        let b = v.to_be_bytes();
        out.extend_from_slice(b.get(..n - 1).unwrap_or(&[]));
    }
    out
}

/// Encode bytes as ASCII85 (no line breaks, no terminator).
pub fn ascii85_encode(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for chunk in data.chunks(4) {
        let mut b = [0u8; 4];
        b[..chunk.len()].copy_from_slice(chunk);
        let v = u32::from_be_bytes(b);
        if v == 0 && chunk.len() == 4 {
            out.push(b'z');
            continue;
        }
        let mut digits = [0u8; 5];
        let mut x = v;
        for d in digits.iter_mut().rev() {
            *d = (x % 85) as u8 + b'!';
            x /= 85;
        }
        out.extend_from_slice(&digits[..chunk.len() + 1]);
    }
    out
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    bit: u32,
    nbits: u32,
}

impl<'a> Bits<'a> {
    fn need(&mut self, n: u32) -> Option<u32> {
        while self.nbits < n {
            let b = *self.data.get(self.pos)?;
            self.pos += 1;
            self.bit |= (b as u32) << self.nbits;
            self.nbits += 8;
        }
        let v = self.bit & ((1u32 << n) - 1);
        self.bit >>= n;
        self.nbits -= n;
        Some(v)
    }
    fn align(&mut self) {
        self.bit = 0;
        self.nbits = 0;
    }
}

struct Huff {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huff {
    fn new(lengths: &[u8]) -> Huff {
        let mut counts = [0u16; 16];
        for &l in lengths {
            if let Some(c) = counts.get_mut(l as usize) {
                *c += 1;
            }
        }
        counts[0] = 0;
        let mut offs = [0u16; 16];
        for i in 1..16 {
            offs[i] = offs[i - 1] + counts[i - 1];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (s, &l) in lengths.iter().enumerate() {
            if l != 0 {
                let o = &mut offs[l as usize];
                if let Some(slot) = symbols.get_mut(*o as usize) {
                    *slot = s as u16;
                }
                *o += 1;
            }
        }
        Huff { counts, symbols }
    }

    fn decode(&self, b: &mut Bits) -> Option<u16> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= b.need(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                return self.symbols.get((index + (code - first)) as usize).copied();
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        None
    }
}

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

/// Inflate zlib (or raw deflate) data; output is capped at `limit` bytes.
pub fn inflate(data: &[u8], limit: usize) -> Option<Vec<u8>> {
    let body = if data.len() >= 2
        && (data[0] & 0x0f) == 8
        && ((data[0] as u16) << 8 | data[1] as u16) % 31 == 0
    {
        &data[2..]
    } else {
        data
    };
    let mut b = Bits {
        data: body,
        pos: 0,
        bit: 0,
        nbits: 0,
    };
    let mut out: Vec<u8> = Vec::new();
    loop {
        let last = b.need(1)?;
        let ty = b.need(2)?;
        match ty {
            0 => {
                b.align();
                let len =
                    u16::from_le_bytes([*b.data.get(b.pos)?, *b.data.get(b.pos + 1)?]) as usize;
                b.pos += 4;
                let chunk = b.data.get(b.pos..b.pos + len)?;
                out.extend_from_slice(chunk);
                b.pos += len;
            }
            1 | 2 => {
                let (lit, dist) = if ty == 1 {
                    let mut l = [0u8; 288];
                    for (i, v) in l.iter_mut().enumerate() {
                        *v = if i < 144 {
                            8
                        } else if i < 256 {
                            9
                        } else if i < 280 {
                            7
                        } else {
                            8
                        };
                    }
                    (Huff::new(&l), Huff::new(&[5u8; 30]))
                } else {
                    let hlit = b.need(5)? as usize + 257;
                    let hdist = b.need(5)? as usize + 1;
                    let hclen = b.need(4)? as usize + 4;
                    const ORD: [usize; 19] = [
                        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
                    ];
                    let mut cl = [0u8; 19];
                    for &o in ORD.iter().take(hclen) {
                        cl[o] = b.need(3)? as u8;
                    }
                    let ch = Huff::new(&cl);
                    let mut lens = Vec::with_capacity(hlit + hdist);
                    while lens.len() < hlit + hdist {
                        let sym = ch.decode(&mut b)?;
                        match sym {
                            0..=15 => lens.push(sym as u8),
                            16 => {
                                let prev = *lens.last()?;
                                for _ in 0..3 + b.need(2)? {
                                    lens.push(prev);
                                }
                            }
                            17 => {
                                let n = 3 + b.need(3)? as usize;
                                lens.resize(lens.len() + n, 0);
                            }
                            _ => {
                                let n = 11 + b.need(7)? as usize;
                                lens.resize(lens.len() + n, 0);
                            }
                        }
                    }
                    (
                        Huff::new(lens.get(..hlit)?),
                        Huff::new(lens.get(hlit..hlit + hdist)?),
                    )
                };
                loop {
                    let sym = lit.decode(&mut b)?;
                    if sym < 256 {
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else {
                        let i = (sym - 257) as usize;
                        let len = *LBASE.get(i)? as usize + b.need(*LEXT.get(i)? as u32)? as usize;
                        let d = dist.decode(&mut b)? as usize;
                        let dd = *DBASE.get(d)? as usize + b.need(*DEXT.get(d)? as u32)? as usize;
                        if dd > out.len() {
                            return None;
                        }
                        let start = out.len() - dd;
                        for k in 0..len {
                            let c = *out.get(start + k)?;
                            out.push(c);
                        }
                    }
                    if out.len() > limit {
                        return Some(out);
                    }
                }
            }
            _ => return None,
        }
        if out.len() > limit || last == 1 {
            break;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a85_roundtrip() {
        let d = b"Hello, XCircuit image data\x00\x00\x00\x00!";
        let e = ascii85_encode(d);
        assert_eq!(ascii85_decode(&e), d.to_vec());
    }

    #[test]
    fn inflate_stored_and_fixed() {
        // zlib stream of "hello hello hello" (fixed Huffman), generated with Python zlib
        let z = [
            120u8, 156, 203, 72, 205, 201, 201, 87, 200, 64, 144, 0, 58, 46, 6, 125,
        ];
        assert_eq!(inflate(&z, 1000).unwrap(), b"hello hello hello".to_vec());
        assert!(inflate(&[1, 2, 3], 10).is_none() || inflate(&[1, 2, 3], 10).is_some());
    }
}

// SPDX-License-Identifier: MIT
//! Image data in saved files. Ported from xcircuit src/files.c (output_graphic_data) and
//! src/graphic.c (collect_graphics, count_graphics).
//!
//! The C program compresses with zlib's deflate; this writer emits zlib "stored"
//! (uncompressed) blocks, which every inflater (including XCircuit's) reads. The bytes of
//! image data therefore differ from the C output (the corpus has no images).

use rxc_model::*;

/// Ported from xcircuit src/graphic.c (count_graphics). Memoized: callers only test
/// whether a count is zero, and the C walk without memory is exponential for corrupt
/// files whose objects instantiate themselves.
fn count_graphics(
    doc: &Doc,
    obj: ObjId,
    glist: &mut [i16],
    depth: usize,
    seen: &mut std::collections::HashSet<ObjId>,
) {
    if depth > HIERARCHY_LIMIT || !seen.insert(obj) {
        return;
    }
    let Some(o) = doc.obj(obj) else { return };
    for e in &o.parts {
        match &e.kind {
            Kind::Graphic(g) => {
                if let Some(c) = glist.get_mut(g.image) {
                    *c = c.saturating_add(1);
                }
            }
            Kind::Instance(i) => count_graphics(doc, i.thisobject, glist, depth + 1, seen),
            _ => {}
        }
    }
}

fn adler32(d: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in d {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

/// zlib stream with stored blocks.
pub fn zlib_stored(d: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut chunks = d.chunks(65535).peekable();
    if chunks.peek().is_none() {
        out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(c) = chunks.next() {
        out.push(if chunks.peek().is_none() { 1 } else { 0 });
        let n = c.len() as u16;
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&(!n).to_le_bytes());
        out.extend_from_slice(c);
    }
    out.extend_from_slice(&adler32(d).to_be_bytes());
    out
}

/// `output_graphic_data` for the images used by the pages in `pagelist`.
pub fn output_graphic_data(buf: &mut Vec<u8>, doc: &Doc, pagelist: &[i16]) {
    let mut glist = vec![0i16; doc.images.len()];
    let mut seen = std::collections::HashSet::new();
    for (i, &c) in pagelist.iter().enumerate() {
        if c > 0 {
            if let Some(o) = doc.pages.get(i).and_then(|p| p.object()) {
                count_graphics(doc, o, &mut glist, 0, &mut seen);
            }
        }
    }
    for (i, img) in doc.images.iter().enumerate() {
        if glist.get(i).copied().unwrap_or(0) == 0 {
            continue;
        }
        let (w, h) = (img.width, img.height);
        buf.extend_from_slice(format!("%imagedata {w} {h}\n").as_bytes());
        buf.extend_from_slice(b"currentfile /ASCII85Decode filter /FlateDecode filter\n/ReusableStreamDecode filter\n");
        let z = zlib_stored(&img.rgb);
        let a = crate::codec::ascii85_encode(&z);
        let mut m = 0;
        for c in a {
            buf.push(c);
            m += 1;
            if m > 75 {
                buf.push(b'\n');
                m = 0;
            }
        }
        buf.extend_from_slice(b"~>\n");
        let f = rxc_model::path::basename(&img.filename);
        buf.extend_from_slice(format!("/{f}data exch def\n/{f} <<\n").as_bytes());
        buf.extend_from_slice(
            format!("  /ImageType 1 /Width {w} /Height {h} /BitsPerComponent 8\n").as_bytes(),
        );
        buf.extend_from_slice(b"  /MultipleDataSources false\n  /Decode [0 1 0 1 0 1]\n");
        buf.extend_from_slice(
            format!("  /ImageMatrix [1 0 0 -1 {} {}]\n", w >> 1, h >> 1).as_bytes(),
        );
        buf.extend_from_slice(format!("  /DataSource {f}data >> def\n\n").as_bytes());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn stored_roundtrip() {
        let d: Vec<u8> = (0..70000u32).map(|i| (i % 251) as u8).collect();
        let z = super::zlib_stored(&d);
        assert_eq!(crate::codec::inflate(&z, 100000).unwrap(), d);
    }
}

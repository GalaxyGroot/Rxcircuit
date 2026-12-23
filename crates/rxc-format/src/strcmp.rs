// SPDX-License-Identifier: MIT
//! Label string comparison. Ported from xcircuit src/text.c (stringcomp,
//! stringcomprelaxed).

use rxc_model::StringPart;

/// `stringcomp`: true if the strings are equal (only text, scale, color, font and kern
/// data are compared; other parts compare by type).
pub fn stringcomp(a: &[StringPart], b: &[StringPart]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    for (x, y) in a.iter().zip(b) {
        if x.type_code() != y.type_code() {
            return false;
        }
        match (x, y) {
            (StringPart::Text(p), StringPart::Text(q)) if p != q => return false,
            (StringPart::Scale(p), StringPart::Scale(q)) if p != q => return false,
            (StringPart::Color(p), StringPart::Color(q)) if p != q => return false,
            (StringPart::Font(p), StringPart::Font(q)) if p != q => return false,
            (StringPart::Kern(p1, p2), StringPart::Kern(q1, q2)) if p1 != q1 || p2 != q2 => {
                return false
            }
            _ => {}
        }
    }
    true
}

/// `stringcomprelaxed`: compare the text only (font and other changes ignored).
pub fn stringcomprelaxed(a: &[StringPart], b: &[StringPart]) -> bool {
    let text = |s: &[StringPart]| -> Vec<u8> {
        let mut out = Vec::new();
        for p in s {
            if let StringPart::Text(t) = p {
                out.extend_from_slice(t);
            }
        }
        out
    };
    text(a) == text(b)
}

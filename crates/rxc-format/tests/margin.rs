// SPDX-License-Identifier: MIT
//! Margin-stop line breaking (rxc_text::margin) with the real startup fonts.

use rxc_format::Env;
use rxc_model::*;
use std::path::PathBuf;

#[test]
fn margin_breaks_lines_within_width() {
    let env = Env {
        lib_dirs: vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/lib")],
    };
    let mut doc = Doc::new();
    rxc_format::fonts::startup(&mut doc, &env);
    let f = doc.font_index("Helvetica").expect("Helvetica") as i32;
    let mut l = Label {
        position: Point::default(),
        rotation: 0.0,
        scale: 1.0,
        anchor: 0,
        pin: 0,
        string: vec![
            StringPart::Font(f),
            StringPart::MarginStop(300),
            StringPart::Text(
                b"the quick brown fox jumps over the lazy dog again and again".to_vec(),
            ),
        ],
    };
    rxc_text::margin::check_margin_stop(&doc, &mut l, false);
    let breaks = l
        .string
        .iter()
        .filter(|p| matches!(p, StringPart::Return(1)))
        .count();
    assert!(breaks >= 2, "expected automatic breaks, got {:?}", l.string);
    // every line fits the margin
    let mut line: Vec<StringPart> = vec![StringPart::Font(f)];
    for p in &l.string {
        if matches!(p, StringPart::Return(_)) {
            assert!(
                rxc_text::ulength_parts(&doc, &line).width <= 300 + 20,
                "line too wide: {line:?}"
            );
            line = vec![StringPart::Font(f)];
        } else if let StringPart::Text(_) = p {
            line.push(p.clone());
        }
    }
    // automatic breaks are not saved, and removing them restores the text
    rxc_text::margin::remove_margin_newlines(&mut l.string);
    let text: Vec<u8> = l
        .string
        .iter()
        .filter_map(|p| {
            if let StringPart::Text(t) = p {
                Some(t.clone())
            } else {
                None
            }
        })
        .flatten()
        .collect();
    assert_eq!(
        text,
        b"the quick brown fox jumps over the lazy dog again and again".to_vec()
    );
}

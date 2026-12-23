// SPDX-License-Identifier: MIT
//! `render_instance_view` (the editor window's view): with the page frame's transform it
//! draws exactly what `render_page_rgba` draws; panning shifts the drawing.
#![allow(clippy::unwrap_used)]

use rxc_format::Env;
use rxc_model::params::NoEval;
use rxc_model::Doc;
use rxc_render::{render_instance_view, render_page_rgba, view_matrix, RenderOptions};
use std::path::PathBuf;

fn load(name: &str) -> Doc {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let env = Env {
        lib_dirs: vec![root.join("runtime/lib")],
    };
    let mut doc = Doc::new();
    rxc_format::fonts::startup(&mut doc, &env);
    let f = root.join("reference/corpus/examples").join(name);
    rxc_format::loadfile(&mut doc, &env, &mut NoEval, &f.to_string_lossy()).unwrap();
    doc
}

#[test]
fn view_matches_page_render() {
    let mut doc = load("analog1.ps");
    let page = doc.page;
    let (w, h) = (300u32, 200u32);
    let reference = render_page_rgba(
        &mut doc,
        &mut NoEval,
        page,
        &RenderOptions {
            size: Some((w, h)),
            ..RenderOptions::default()
        },
    );
    let pg = &doc.pages[page];
    let inst = pg.pageinst.clone().unwrap();
    let ww = pg.wirewidth;
    // the page frame: view box (bbox + 6 margin) fitted and centered
    let bb = inst.bbox;
    let (vbw, vbh) = (bb.width as f32 + 6.0, bb.height as f32 + 6.0);
    let s = (w as f32 / vbw).min(h as f32 / vbh);
    let ox = (w as f32 - s * vbw) / 2.0;
    let oy = (h as f32 - s * vbh) / 2.0;
    let x0 = bb.lowerleft.x as f32 - 6.0 - ox / s;
    let y0 = bb.lowerleft.y as f32 - oy / s;
    let m = view_matrix(s, x0, y0, h as f32);
    let img = render_instance_view(&mut doc, &mut NoEval, &inst, ww, &m, w, h);
    assert_eq!((img.width, img.height), (w, h));
    let diff = img
        .data
        .iter()
        .zip(&reference.data)
        .filter(|(a, b)| (**a as i32 - **b as i32).abs() > 2)
        .count();
    assert!(diff < 50, "{diff} bytes differ");
    assert!(img.data.iter().any(|&b| b < 128), "nothing drawn");
    // pan by 10 pixels to the right: pixel (x, y) moves to (x + 10, y)
    let m2 = view_matrix(s, x0 - 10.0 / s, y0, h as f32);
    let img2 = render_instance_view(&mut doc, &mut NoEval, &inst, ww, &m2, w, h);
    let px = |im: &rxc_render::Image, x: u32, y: u32| im.pixel(x, y).unwrap();
    let mut same = 0;
    let mut dark = 0;
    for y in 0..h {
        for x in 0..w - 10 {
            if px(&img, x, y)[0] < 128 {
                dark += 1;
                if px(&img2, x + 10, y)[0] < 128 {
                    same += 1;
                }
            }
        }
    }
    assert!(dark > 0 && same * 10 >= dark * 9, "{same}/{dark}");
}

#[test]
fn degenerate_view_is_blank() {
    let mut doc = load("analog1.ps");
    let inst = doc.pages[doc.page].pageinst.clone().unwrap();
    let m = view_matrix(f32::NAN, 0.0, 0.0, 10.0);
    let img = render_instance_view(&mut doc, &mut NoEval, &inst, 2.0, &m, 10, 0);
    assert_eq!((img.width, img.height), (10, 1));
    assert!(img.data.iter().all(|&b| b == 255));
}

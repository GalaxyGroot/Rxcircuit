// SPDX-License-Identifier: MIT
//! Scripted tool tests: event sequences per tool, checking the document, the
//! selection, the event mode and the undo history.

use super::*;
use crate::testutil::{engine, env};
use crate::Engine;
use rxc_model::params::NoEval;

fn blank() -> Engine {
    let mut e = Engine::new(env());
    assert!(e.change_page(0).is_ok());
    e
}

fn parts(e: &mut Engine) -> Vec<Shared<Element>> {
    let o = e.top_obj().unwrap();
    e.doc.obj(o).unwrap().parts.clone()
}

fn snapshot(e: &Engine) -> (Vec<Shared<Object>>, Vec<Page>) {
    (e.doc.objects.clone(), e.doc.pages.clone())
}

fn ev(e: &mut Engine, t: ToolEvent) -> ToolResult {
    e.tool_event(t, &mut NoEval)
}

fn motion(e: &mut Engine, x: f64, y: f64) -> ToolResult {
    ev(e, ToolEvent::Motion { x, y })
}

fn press(e: &mut Engine, x: f64, y: f64, button: u8) -> ToolResult {
    ev(
        e,
        ToolEvent::Press {
            x,
            y,
            button,
            mods: Mods::default(),
        },
    )
}

fn release(e: &mut Engine, x: f64, y: f64, button: u8) -> ToolResult {
    ev(
        e,
        ToolEvent::Release {
            x,
            y,
            button,
            mods: Mods::default(),
        },
    )
}

/// A quick press and release ("tap"). Depending on the mode the action runs on the
/// press (no "hold" binding applies) or on the release (a tap): the results merge.
fn click(e: &mut Engine, x: f64, y: f64, button: u8) -> ToolResult {
    let a = press(e, x, y, button);
    let mut b = release(e, x, y, button);
    b.handled |= a.handled;
    b.committed |= a.committed;
    b.warp = b.warp.or(a.warp);
    let mut req = a.requests;
    req.extend(b.requests);
    b.requests = req;
    b
}

/// Press, hold (timer expired), and release at another point ("press-drag").
fn drag(e: &mut Engine, from: (f64, f64), to: (f64, f64), button: u8) -> ToolResult {
    press(e, from.0, from.1, button);
    ev(e, ToolEvent::Hold);
    motion(e, (from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
    motion(e, to.0, to.1);
    release(e, to.0, to.1, button)
}

fn key(e: &mut Engine, name: &str) -> ToolResult {
    ev(
        e,
        ToolEvent::Key {
            name: name.into(),
            mods: Mods::default(),
        },
    )
}

fn undo_len(e: &Engine) -> usize {
    e.history_len().0
}

fn poly_points(el: &Element) -> Vec<(i16, i16)> {
    el.as_polygon()
        .unwrap()
        .points
        .iter()
        .map(|p| (p.x, p.y))
        .collect()
}

// ---------------------------------------------------------------------- wire

#[test]
fn wire_clicks_snap_and_finish() {
    let mut e = blank();
    assert!(e.set_button1(&Tool::Wire));
    let h0 = undo_len(&e);
    let r = click(&mut e, 10.0, 10.0, 1);
    assert_eq!(r.mode, WIRE_MODE);
    assert_eq!(r.mode_name(), "wire");
    assert_eq!(r.preview.editing.len(), 1);
    motion(&mut e, 100.0, 7.0);
    let r = click(&mut e, 100.0, 7.0, 1);
    assert_eq!(r.mode, WIRE_MODE);
    assert!(!r.committed);
    // middle button finishes ("Finish Element")
    let r = click(&mut e, 100.0, 100.0, 2);
    assert_eq!(r.mode, NORMAL_MODE);
    assert!(r.committed);
    let p = parts(&mut e);
    assert_eq!(p.len(), 1);
    assert_eq!(poly_points(&p[0]), vec![(16, 16), (96, 0), (96, 96)]);
    assert_eq!(p[0].as_polygon().unwrap().style, e.settings.style);
    assert_eq!(undo_len(&e), h0 + 1);
    assert!(e.sel.is_empty());
    assert!(e.undo());
    assert!(parts(&mut e).is_empty());
    assert!(e.redo());
    assert_eq!(poly_points(&parts(&mut e)[0]).len(), 3);
}

#[test]
fn wire_manhattan_cancel_last_and_cancel() {
    let mut e = blank();
    e.settings.manhatn = true;
    e.set_button1(&Tool::Wire);
    let before = snapshot(&e);
    let h0 = undo_len(&e);
    click(&mut e, 0.0, 0.0, 1);
    motion(&mut e, 100.0, 30.0);
    {
        let p = parts(&mut e);
        assert_eq!(poly_points(&p[0]), vec![(0, 0), (96, 0)]);
    }
    click(&mut e, 100.0, 30.0, 1);
    motion(&mut e, 100.0, 200.0);
    click(&mut e, 100.0, 200.0, 1);
    assert_eq!(poly_points(&parts(&mut e)[0]).len(), 4);
    // right button: "Cancel Last" backs up one point
    let r = click(&mut e, 100.0, 200.0, 3);
    assert_eq!(r.mode, WIRE_MODE);
    assert_eq!(poly_points(&parts(&mut e)[0]).len(), 3);
    // Escape cancels the whole wire: no change, no undo step
    let r = key(&mut e, "Escape");
    assert_eq!(r.mode, NORMAL_MODE);
    assert!(!r.committed);
    assert_eq!(snapshot(&e), before);
    assert_eq!(undo_len(&e), h0);
}

#[test]
fn wire_double_click_at_start_is_no_wire() {
    let mut e = blank();
    e.set_button1(&Tool::Wire);
    let before = snapshot(&e);
    click(&mut e, 32.0, 32.0, 1);
    let r = click(&mut e, 32.0, 32.0, 1);
    assert_eq!(r.mode, NORMAL_MODE);
    assert_eq!(snapshot(&e), before);
    assert_eq!(undo_len(&e), 0);
}

// ---------------------------------------------------------------------- box

#[test]
fn box_from_two_corners() {
    let mut e = blank();
    let r = e.tool_start(&Tool::Box, 1.0, -1.0, &mut NoEval);
    assert!(r.handled);
    assert_eq!(r.mode, BOX_MODE);
    motion(&mut e, 65.0, 50.0);
    let r = click(&mut e, 65.0, 50.0, 1);
    assert_eq!(r.mode, NORMAL_MODE);
    assert!(r.committed);
    let p = parts(&mut e);
    assert_eq!(poly_points(&p[0]), vec![(0, 0), (0, 48), (64, 48), (64, 0)]);
    assert_eq!(p[0].as_polygon().unwrap().style & UNCLOSED, 0);
    assert_eq!(undo_len(&e), 1);
    assert!(e.undo());
    assert!(parts(&mut e).is_empty());
}

#[test]
fn degenerate_box_is_dropped() {
    let mut e = blank();
    let before = snapshot(&e);
    e.tool_start(&Tool::Box, 0.0, 0.0, &mut NoEval);
    motion(&mut e, 64.0, 0.0);
    let r = click(&mut e, 64.0, 0.0, 1);
    assert_eq!(r.mode, NORMAL_MODE);
    assert!(!r.committed);
    assert_eq!(snapshot(&e), before);
}

// ---------------------------------------------------------------------- arc

#[test]
fn arc_center_radius_then_angles() {
    let mut e = blank();
    e.tool_start(&Tool::Arc, 0.0, 0.0, &mut NoEval);
    assert_eq!(e.eventmode, ARC_MODE);
    motion(&mut e, 64.0, 0.0);
    let r = click(&mut e, 64.0, 0.0, 1);
    assert_eq!(r.mode, ARC_MODE);
    // the pointer jumps to the first endpoint (angle1 = 0)
    assert_eq!(r.warp, Some(Point::new(64, 0)));
    motion(&mut e, 0.0, 64.0);
    let r = click(&mut e, 0.0, 64.0, 2);
    assert_eq!(r.mode, NORMAL_MODE);
    assert!(r.committed);
    let p = parts(&mut e);
    let Kind::Arc(a) = &p[0].kind else {
        panic!("not an arc")
    };
    assert_eq!((a.radius, a.yaxis), (64, 64));
    assert_eq!((a.angle1, a.angle2), (90.0, 360.0));
    assert_eq!(a.position, Point::new(0, 0));
    assert_eq!(undo_len(&e), 1);
}

#[test]
fn arc_cancel_and_zero_radius() {
    let mut e = blank();
    let before = snapshot(&e);
    e.tool_start(&Tool::Arc, 0.0, 0.0, &mut NoEval);
    motion(&mut e, 64.0, 0.0);
    click(&mut e, 64.0, 0.0, 1);
    let r = ev(&mut e, ToolEvent::Cancel);
    assert_eq!(r.mode, NORMAL_MODE);
    assert_eq!(snapshot(&e), before);
    // finishing with radius 0 drops the arc
    e.tool_start(&Tool::Arc, 0.0, 0.0, &mut NoEval);
    let r = ev(&mut e, ToolEvent::Finish);
    assert_eq!(r.mode, NORMAL_MODE);
    assert_eq!(snapshot(&e), before);
    assert_eq!(undo_len(&e), 0);
}

// ---------------------------------------------------------------------- spline

#[test]
fn spline_endpoint_then_control_points() {
    let mut e = blank();
    e.tool_start(&Tool::Spline, 0.0, 0.0, &mut NoEval);
    assert_eq!(e.eventmode, SPLINE_MODE);
    motion(&mut e, 128.0, 0.0);
    let ctrl = |e: &mut Engine| match &parts(e)[0].kind {
        Kind::Spline(s) => s.ctrl.map(|p| (p.x, p.y)),
        _ => panic!("not a spline"),
    };
    // the endpoint drags its control point along
    assert_eq!(ctrl(&mut e), [(0, 0), (16, 0), (112, 0), (128, 0)]);
    let r = click(&mut e, 128.0, 0.0, 1);
    assert_eq!(r.warp, Some(Point::new(112, 0)));
    motion(&mut e, 112.0, 64.0);
    assert_eq!(ctrl(&mut e)[2], (112, 64));
    let r = click(&mut e, 112.0, 64.0, 2);
    assert!(r.committed);
    assert_eq!(r.mode, NORMAL_MODE);
    assert_eq!(ctrl(&mut e), [(0, 0), (16, 0), (112, 64), (128, 0)]);
    assert_eq!(undo_len(&e), 1);
    assert!(e.undo());
    assert!(parts(&mut e).is_empty());
}

// ---------------------------------------------------------------------- text

fn label_text(el: &Element) -> Vec<u8> {
    el.as_label()
        .unwrap()
        .string
        .iter()
        .filter_map(|p| match p {
            StringPart::Text(t) => Some(t.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

#[test]
fn text_entry_keys_and_return() {
    let mut e = blank();
    let r = e.tool_start(&Tool::Text, 10.0, 10.0, &mut NoEval);
    assert_eq!(r.mode, TEXT_MODE);
    assert_eq!(r.preview.text_cursor.map(|c| c.pos), Some(1));
    key(&mut e, "a");
    key(&mut e, "w"); // bound to "Wire", but typed in text mode
    key(&mut e, "BackSpace");
    ev(&mut e, ToolEvent::Text("bc".into()));
    key(&mut e, "Left");
    key(&mut e, "X");
    let r = key(&mut e, "Return");
    assert_eq!(r.mode, NORMAL_MODE);
    assert!(r.committed);
    let p = parts(&mut e);
    assert_eq!(p.len(), 1);
    assert_eq!(label_text(&p[0]), b"abXc".to_vec());
    let l = p[0].as_label().unwrap();
    assert_eq!(l.position, Point::new(16, 16));
    assert!(matches!(l.string.first(), Some(StringPart::Font(_))));
    assert_eq!(undo_len(&e), 1);
}

#[test]
fn text_empty_or_cancelled_leaves_nothing() {
    let mut e = blank();
    let before = snapshot(&e);
    e.tool_start(&Tool::Text, 0.0, 0.0, &mut NoEval);
    key(&mut e, "Return");
    assert_eq!(snapshot(&e), before);
    e.tool_start(&Tool::PinLabel, 0.0, 0.0, &mut NoEval);
    key(&mut e, "a");
    let r = key(&mut e, "Escape");
    assert_eq!(r.mode, NORMAL_MODE);
    assert_eq!(snapshot(&e), before);
    assert_eq!(undo_len(&e), 0);
}

#[test]
fn pin_label_color_and_click_finishes() {
    let mut e = blank();
    e.tool_start(&Tool::PinLabel, 0.0, 0.0, &mut NoEval);
    ev(&mut e, ToolEvent::Text("in".into()));
    let r = click(&mut e, 300.0, 300.0, 1); // Button1 is "Text Return" in text mode
    assert_eq!(r.mode, NORMAL_MODE);
    let p = parts(&mut e);
    assert_eq!(p[0].as_label().unwrap().pin, LOCAL);
    assert_eq!(p[0].color, LOCALPINCOLOR);
}

#[test]
fn edit_label_text() {
    let mut e = blank();
    e.tool_start(&Tool::Text, 0.0, 0.0, &mut NoEval);
    ev(&mut e, ToolEvent::Text("abc".into()));
    key(&mut e, "Return");
    let before = snapshot(&e);
    let r = e.tool_start(&Tool::Edit, 2.0, 5.0, &mut NoEval);
    assert_eq!(r.mode, ETEXT_MODE);
    key(&mut e, "End");
    ev(&mut e, ToolEvent::Text("d".into()));
    let r = key(&mut e, "Return");
    assert!(r.committed);
    assert_eq!(label_text(&parts(&mut e)[0]), b"abcd".to_vec());
    assert_eq!(undo_len(&e), 2);
    // cancel restores the text
    e.tool_start(&Tool::Edit, 2.0, 5.0, &mut NoEval);
    key(&mut e, "BackSpace");
    key(&mut e, "Escape");
    assert_eq!(label_text(&parts(&mut e)[0]), b"abcd".to_vec());
    assert_eq!(undo_len(&e), 2);
    assert!(e.undo());
    assert_eq!(snapshot(&e), before);
}

// ---------------------------------------------------------------------- select

fn first_poly(e: &mut Engine) -> (usize, Vec<Point>) {
    let p = parts(e);
    p.iter()
        .enumerate()
        .find_map(|(i, el)| el.as_polygon().map(|q| (i, q.points.clone())))
        .unwrap()
}

#[test]
fn click_select_and_unselect() {
    let mut e = engine();
    let (i, pts) = first_poly(&mut e);
    let at = pts[0];
    // middle-button tap: "Select"
    let r = click(&mut e, at.x as f64, at.y as f64, 2);
    assert!(r.handled);
    assert_eq!(r.mode, NORMAL_MODE);
    assert_eq!(e.sel.len(), 1);
    let picked = e.sel[0];
    assert!(matches!(parts(&mut e)[picked].kind, Kind::Polygon(_)) || picked == i);
    // "x": unselect the element under the pointer
    key(&mut e, "x");
    assert!(e.sel.is_empty());
    assert_eq!(undo_len(&e), 0);
}

#[test]
fn select_area_selects_inside_only() {
    let mut e = engine();
    let n = parts(&mut e).len();
    // hold the middle button: "Select Box"
    let r = drag(&mut e, (-5000.0, -5000.0), (5000.0, 5000.0), 2);
    assert_eq!(r.mode, NORMAL_MODE);
    assert_eq!(e.sel.len(), n);
    e.unselect_all();
    // a box with nothing in it selects nothing
    press(&mut e, 20000.0, 20000.0, 2);
    ev(&mut e, ToolEvent::Hold);
    let r = motion(&mut e, 20100.0, 20100.0);
    assert_eq!(r.mode, SELAREA_MODE);
    assert!(r.preview.selbox.is_some());
    release(&mut e, 20100.0, 20100.0, 2);
    assert!(e.sel.is_empty());
    assert_eq!(undo_len(&e), 0);
}

// ---------------------------------------------------------------------- move / copy

#[test]
fn drag_move_is_one_undo_step() {
    let mut e = engine();
    let (i, pts) = first_poly(&mut e);
    let at = pts[0];
    let before = snapshot(&e);
    e.sel = vec![i];
    // hold the left button: "Move"
    let r = drag(
        &mut e,
        (at.x as f64, at.y as f64),
        (at.x as f64 + 32.0, at.y as f64 + 64.0),
        1,
    );
    assert_eq!(r.mode, NORMAL_MODE);
    assert!(r.committed);
    let moved = poly_points(&parts(&mut e)[i]);
    let s0 = e.snap(at);
    let s1 = e.snap(Point::new(at.x + 32, at.y + 64));
    let (dx, dy) = (s1.x - s0.x, s1.y - s0.y);
    assert_eq!(
        moved,
        pts.iter().map(|p| (p.x + dx, p.y + dy)).collect::<Vec<_>>()
    );
    assert_eq!(undo_len(&e), 1);
    assert!(e.sel.is_empty());
    assert!(e.undo());
    assert_eq!(snapshot(&e).0, before.0);
}

#[test]
fn move_cancel_and_rotate_during_move() {
    let mut e = engine();
    let (i, pts) = first_poly(&mut e);
    let before = snapshot(&e);
    e.sel = vec![i];
    let at = pts[0];
    let r = e.tool_start(&Tool::Move, at.x as f64, at.y as f64, &mut NoEval);
    assert_eq!(r.mode, MOVE_MODE);
    motion(&mut e, at.x as f64 + 100.0, at.y as f64);
    key(&mut e, "r"); // rotate 15 degrees while moving
    key(&mut e, "f"); // flip while moving
    let r = key(&mut e, "Escape");
    assert_eq!(r.mode, NORMAL_MODE);
    assert_eq!(snapshot(&e), before);
    assert_eq!(undo_len(&e), 0);
    // same with a click to place: one undo step for move + rotation
    e.sel = vec![i];
    e.tool_start(&Tool::Move, at.x as f64, at.y as f64, &mut NoEval);
    motion(&mut e, at.x as f64 + 100.0, at.y as f64);
    key(&mut e, "r");
    let r = click(&mut e, at.x as f64 + 100.0, at.y as f64, 1);
    assert_eq!(r.mode, NORMAL_MODE);
    assert_eq!(undo_len(&e), 1);
    assert_ne!(
        poly_points(&parts(&mut e)[i]),
        pts.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>()
    );
    assert!(e.undo());
    assert_eq!(snapshot(&e).0, before.0);
}

#[test]
fn copy_places_until_finished() {
    let mut e = engine();
    let (i, pts) = first_poly(&mut e);
    let n = parts(&mut e).len();
    e.sel = vec![i];
    let at = pts[0];
    let r = e.tool_start(&Tool::Copy, at.x as f64, at.y as f64, &mut NoEval);
    assert_eq!(r.mode, COPY_MODE);
    motion(&mut e, at.x as f64 + 64.0, at.y as f64);
    let r = click(&mut e, at.x as f64 + 64.0, at.y as f64, 1); // "Continue Copy"
    assert_eq!(r.mode, COPY_MODE);
    assert!(r.committed);
    motion(&mut e, at.x as f64 + 128.0, at.y as f64);
    let r = click(&mut e, at.x as f64 + 128.0, at.y as f64, 2); // "Finish Copy"
    assert_eq!(r.mode, NORMAL_MODE);
    let p = parts(&mut e);
    assert_eq!(p.len(), n + 2);
    let ex = |k: usize| poly_points(&p[k])[0];
    let s = e.snap(at);
    assert_eq!(ex(n), (s.x + 64, s.y));
    assert_eq!(ex(n + 1), (s.x + 128, s.y));
    assert_eq!(undo_len(&e), 2);
    assert!(e.undo());
    assert_eq!(parts(&mut e).len(), n + 1);
}

#[test]
fn copy_cancel_drops_floating_copy() {
    let mut e = engine();
    let (i, pts) = first_poly(&mut e);
    let before = snapshot(&e);
    e.sel = vec![i];
    e.tool_start(&Tool::Copy, pts[0].x as f64, pts[0].y as f64, &mut NoEval);
    motion(&mut e, 500.0, 500.0);
    let r = click(&mut e, 500.0, 500.0, 3); // right button: "Cancel"
    assert_eq!(r.mode, NORMAL_MODE);
    assert_eq!(snapshot(&e), before);
    assert_eq!(undo_len(&e), 0);
}

#[test]
fn place_library_instance() {
    let mut e = blank();
    let before = snapshot(&e);
    let place = Tool::Place {
        name: "dot".into(),
        copy: false,
    };
    let r = e.tool_start(&place, 5.0, 5.0, &mut NoEval);
    assert!(r.handled, "no dot object in the startup libraries");
    assert_eq!(r.mode, MOVE_MODE);
    motion(&mut e, 100.0, 50.0);
    let r = click(&mut e, 100.0, 50.0, 1);
    assert_eq!(r.mode, NORMAL_MODE);
    let p = parts(&mut e);
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].as_instance().unwrap().position, Point::new(96, 48));
    assert_eq!(undo_len(&e), 1);
    // cancelled placement leaves nothing
    assert!(e.undo());
    e.tool_start(&place, 5.0, 5.0, &mut NoEval);
    key(&mut e, "Escape");
    assert_eq!(snapshot(&e), before);
    // repeated placement in the copy mode
    let r = e.tool_start(
        &Tool::Place {
            name: "dot".into(),
            copy: true,
        },
        0.0,
        0.0,
        &mut NoEval,
    );
    assert_eq!(r.mode, COPY_MODE);
    click(&mut e, 32.0, 0.0, 1);
    click(&mut e, 64.0, 0.0, 1);
    click(&mut e, 96.0, 0.0, 2);
    assert_eq!(parts(&mut e).len(), 3);
    assert!(e.tool.live.is_none());
}

// ---------------------------------------------------------------------- rotate / flip / join

#[test]
fn rotate_and_flip_in_normal_mode() {
    let mut e = blank();
    e.tool_start(&Tool::Box, 0.0, 0.0, &mut NoEval);
    motion(&mut e, 64.0, 32.0);
    click(&mut e, 64.0, 32.0, 1);
    e.sel = vec![0];
    motion(&mut e, 0.0, 0.0);
    let r = key(&mut e, "R"); // rotate -15 ... "R" is Rotate -15
    assert!(r.committed);
    assert_eq!(undo_len(&e), 2);
    let r = key(&mut e, "F"); // flip vertically
    assert!(r.committed);
    assert_eq!(undo_len(&e), 3);
    assert!(e.undo());
    assert!(e.undo());
    assert_eq!(
        poly_points(&parts(&mut e)[0]),
        vec![(0, 0), (0, 32), (64, 32), (64, 0)]
    );
}

#[test]
fn join_and_unjoin_by_key() {
    let mut e = blank();
    e.set_button1(&Tool::Wire);
    click(&mut e, 0.0, 0.0, 1);
    click(&mut e, 64.0, 0.0, 2);
    click(&mut e, 64.0, 0.0, 1);
    click(&mut e, 64.0, 64.0, 2);
    assert_eq!(parts(&mut e).len(), 2);
    e.sel = vec![0, 1];
    let r = key(&mut e, "j");
    assert!(r.committed);
    let p = parts(&mut e);
    assert_eq!(p.len(), 1);
    assert_eq!(poly_points(&p[0]), vec![(0, 0), (64, 0), (64, 64)]);
    assert_eq!(undo_len(&e), 3);
    assert!(e.undo());
    assert_eq!(parts(&mut e).len(), 2);
}

// ---------------------------------------------------------------------- point edit

#[test]
fn edit_box_corner_keeps_box_shape() {
    let mut e = blank();
    e.tool_start(&Tool::Box, 0.0, 0.0, &mut NoEval);
    motion(&mut e, 64.0, 64.0);
    click(&mut e, 64.0, 64.0, 1);
    let before = snapshot(&e);
    let r = e.tool_start(&Tool::Edit, 62.0, 62.0, &mut NoEval);
    assert_eq!(r.mode, EPOLY_MODE);
    assert_eq!(r.warp, Some(Point::new(64, 64)));
    motion(&mut e, 96.0, 128.0);
    // MANHATTAN box edit: the neighbours follow
    assert_eq!(
        poly_points(&parts(&mut e)[0]),
        vec![(0, 0), (0, 128), (96, 128), (96, 0)]
    );
    let r = click(&mut e, 96.0, 128.0, 2);
    assert_eq!(r.mode, NORMAL_MODE);
    assert!(r.committed);
    assert_eq!(undo_len(&e), 2);
    assert!(e.undo());
    assert_eq!(snapshot(&e).0, before.0);
    // cancelled edit
    e.tool_start(&Tool::Edit, 62.0, 62.0, &mut NoEval);
    motion(&mut e, 200.0, 200.0);
    key(&mut e, "Escape");
    assert_eq!(snapshot(&e).0, before.0);
    assert_eq!(undo_len(&e), 1);
}

#[test]
fn edit_wire_points_next_insert_delete() {
    let mut e = blank();
    e.settings.boxedit = 0;
    e.set_button1(&Tool::Wire);
    click(&mut e, 0.0, 0.0, 1);
    click(&mut e, 64.0, 0.0, 1);
    click(&mut e, 64.0, 64.0, 2);
    e.tool_start(&Tool::Edit, 0.0, 0.0, &mut NoEval);
    assert_eq!(e.eventmode, EPOLY_MODE);
    // Button1 in EPOLY_MODE: "Next Point"
    let r = click(&mut e, 0.0, 0.0, 1);
    assert_eq!(r.warp, Some(Point::new(64, 0)));
    key(&mut e, "i"); // insert a point (duplicate of the edit point)
    assert_eq!(poly_points(&parts(&mut e)[0]).len(), 4);
    motion(&mut e, 32.0, -32.0);
    assert_eq!(poly_points(&parts(&mut e)[0])[1], (32, -32));
    key(&mut e, "d"); // delete it again: back to the original points
    assert_eq!(
        poly_points(&parts(&mut e)[0]),
        vec![(0, 0), (64, 0), (64, 64)]
    );
    // the edit point went back to point 0; finishing at (16, 16) moves it there
    let r = click(&mut e, 16.0, 16.0, 2);
    assert_eq!(r.mode, NORMAL_MODE);
    assert!(r.committed);
    assert_eq!(
        poly_points(&parts(&mut e)[0]),
        vec![(16, 16), (64, 0), (64, 64)]
    );
    assert_eq!(undo_len(&e), 2);
}

#[test]
fn edit_arc_radius() {
    let mut e = blank();
    e.tool_start(&Tool::Arc, 0.0, 0.0, &mut NoEval);
    motion(&mut e, 64.0, 0.0);
    click(&mut e, 64.0, 0.0, 2);
    let r = e.tool_start(&Tool::Edit, 60.0, 2.0, &mut NoEval);
    assert_eq!(r.mode, EARC_MODE);
    motion(&mut e, 128.0, 0.0);
    let r = click(&mut e, 128.0, 0.0, 2);
    assert!(r.committed);
    let Kind::Arc(a) = &parts(&mut e)[0].kind else {
        panic!("not an arc")
    };
    assert_eq!((a.radius, a.yaxis), (128, 128));
}

// ---------------------------------------------------------------------- misc functions

#[test]
fn undo_redo_and_delete_keys() {
    let mut e = blank();
    e.tool_start(&Tool::Box, 0.0, 0.0, &mut NoEval);
    motion(&mut e, 64.0, 64.0);
    click(&mut e, 64.0, 64.0, 1);
    motion(&mut e, 0.0, 32.0);
    let r = key(&mut e, "d"); // delete the element under the pointer
    assert!(r.committed);
    assert!(parts(&mut e).is_empty());
    key(&mut e, "u");
    assert_eq!(parts(&mut e).len(), 1);
    key(&mut e, "U");
    assert!(parts(&mut e).is_empty());
}

#[test]
fn pan_drag_requests_view_change() {
    let mut e = blank();
    e.set_button1(&Tool::Pan);
    let r = click(&mut e, 0.0, 0.0, 1);
    assert_eq!(r.mode, PAN_MODE);
    motion(&mut e, 100.0, 50.0);
    let r = click(&mut e, 100.0, 50.0, 1);
    assert_eq!(r.mode, NORMAL_MODE);
    let p = r.requests.iter().find(|q| q.function == "Pan").unwrap();
    assert_eq!(p.delta, Some(Point::new(-96, -48)));
    // view functions are handed to the UI
    let r = key(&mut e, "Z");
    assert_eq!(
        r.requests.first().map(|q| q.function.as_str()),
        Some("Zoom In")
    );
}

#[test]
fn rescale_label() {
    let mut e = blank();
    e.tool_start(&Tool::Text, 0.0, 0.0, &mut NoEval);
    ev(&mut e, ToolEvent::Text("Hello".into()));
    key(&mut e, "Return");
    e.sel = vec![0];
    let r = e.tool_start(&Tool::Rescale, 0.0, 0.0, &mut NoEval);
    assert_eq!(r.mode, RESCALE_MODE);
    let r = motion(&mut e, 400.0, 100.0);
    assert!(r.preview.rescale_box.is_some());
    let r = click(&mut e, 400.0, 100.0, 1);
    assert_eq!(r.mode, NORMAL_MODE);
    let s = parts(&mut e)[0].as_label().unwrap().scale;
    assert!(s > 1.0, "scale {s}");
    assert_eq!(undo_len(&e), 2);
}

// ---------------------------------------------------------------------- robustness

#[test]
fn bad_input_never_panics() {
    let mut e = engine();
    let before = snapshot(&e);
    for (x, y) in [
        (f64::NAN, 0.0),
        (0.0, f64::INFINITY),
        (1e300, -1e300),
        (-40000.0, 40000.0),
    ] {
        for b in [0u8, 1, 2, 3, 4, 5, 9, 255] {
            let r = press(&mut e, x, y, b);
            if x.is_nan() || y.is_infinite() {
                assert!(!r.handled);
            }
            release(&mut e, x, y, b);
        }
        motion(&mut e, x, y);
        let _ = e.tool_start(&Tool::Wire, x, y, &mut NoEval);
        let _ = ev(&mut e, ToolEvent::Cancel);
    }
    for k in [
        "",
        "NoSuchKey",
        "Control_",
        "^",
        "Button9",
        "\u{1F600}",
        "F99",
        "KP_77",
    ] {
        key(&mut e, k);
    }
    // functions in the wrong mode
    for f in [
        "Finish Element",
        "Continue Copy",
        "Cancel Last",
        "Next Point",
        "Text Return",
    ] {
        let r = e.function(f, -1, &mut NoEval);
        assert!(!r.handled, "{f}");
    }
    let r = e.function("No Such Function", 0, &mut NoEval);
    assert!(!r.handled);
    ev(&mut e, ToolEvent::Hold);
    ev(&mut e, ToolEvent::Finish);
    ev(&mut e, ToolEvent::Text("abc".into()));
    let place = Tool::Place {
        name: "no such object".into(),
        copy: false,
    };
    assert!(!e.tool_start(&place, 0.0, 0.0, &mut NoEval).handled);
    assert_eq!(e.eventmode, NORMAL_MODE);
    assert_eq!(snapshot(&e).0, before.0);
}

#[test]
fn huge_coordinates_clamp() {
    let mut e = blank();
    e.tool_start(&Tool::Box, 0.0, 0.0, &mut NoEval);
    motion(&mut e, 1e9, 1e9);
    click(&mut e, 1e9, 1e9, 1);
    let p = parts(&mut e);
    let pts = poly_points(&p[0]);
    assert_eq!(pts.len(), 4);
    assert_eq!(pts[0], (0, 0));
    let far = e.snap(Point::new(i16::MAX, i16::MAX));
    assert_eq!(pts[2], (far.x, far.y));
}

#[test]
fn tool_abandoned_when_document_changes_underneath() {
    let mut e = blank();
    e.set_button1(&Tool::Wire);
    click(&mut e, 0.0, 0.0, 1);
    assert_eq!(e.eventmode, WIRE_MODE);
    // another command switches the page in the middle of the wire
    assert!(e.change_page(1).is_ok());
    let r = motion(&mut e, 50.0, 50.0);
    assert_eq!(r.mode, NORMAL_MODE);
    assert!(!e.tool_active());
}

/// A deterministic random event storm: no panics, and when the engine is back in the
/// normal mode with nothing in progress, every change went through the undo history.
#[test]
fn random_event_storm() {
    let mut e = engine();
    // (more than can be set: the whole storm is undone below)
    e.undo_limit = 1000;
    let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
    let mut rnd = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n.max(1)
    };
    let keys = [
        "w",
        "b",
        "a",
        "s",
        "t",
        "c",
        "e",
        "d",
        "r",
        "f",
        "F",
        "j",
        "J",
        "u",
        "U",
        "x",
        "i",
        "Return",
        "Escape",
        "BackSpace",
        "Left",
        "Right",
        "Home",
        "End",
        "S",
        "plus",
        "minus",
        "KP_Add",
        "A",
        "period",
        "bar",
        "T",
    ];
    let tools = [
        Tool::Wire,
        Tool::Box,
        Tool::Arc,
        Tool::Spline,
        Tool::Text,
        Tool::Move,
        Tool::Copy,
        Tool::Edit,
        Tool::SelectArea,
        Tool::Rescale,
        Tool::Join,
        Tool::Unjoin,
        Tool::Dot,
        Tool::Snap,
    ];
    for _ in 0..2000 {
        let x = rnd(1200) as f64 - 600.0;
        let y = rnd(1200) as f64 - 600.0;
        let b = rnd(4) as u8 + 1;
        match rnd(9) {
            0 => {
                press(&mut e, x, y, b);
            }
            1 => {
                release(&mut e, x, y, b);
            }
            2 | 3 => {
                motion(&mut e, x, y);
            }
            4 => {
                ev(&mut e, ToolEvent::Hold);
            }
            5 => {
                let k = keys[rnd(keys.len() as u64) as usize];
                key(&mut e, k);
            }
            6 => {
                let t = &tools[rnd(tools.len() as u64) as usize];
                e.set_button1(t);
            }
            7 => {
                let t = &tools[rnd(tools.len() as u64) as usize];
                e.tool_start(t, x, y, &mut NoEval);
            }
            _ => {
                ev(
                    &mut e,
                    if rnd(2) == 0 {
                        ToolEvent::Cancel
                    } else {
                        ToolEvent::Finish
                    },
                );
            }
        }
        assert!(e.eventmode < EVENT_MODES.len());
    }
    ev(&mut e, ToolEvent::Cancel);
    let r = ev(&mut e, ToolEvent::Cancel);
    assert!(!e.tool_active());
    assert_eq!(r.mode, NORMAL_MODE);
    // Every document change went through the undo history: undoing everything gives
    // back the loaded document (as long as the history limit was not reached).
    assert!(
        e.history_len().0 < e.undo_limit,
        "raise the limit or shorten the storm"
    );
    assert!(
        e.history_len().0 > 10,
        "the storm made too few changes: {:?}",
        e.history_len()
    );
    while e.undo() {}
    let fresh = engine();
    assert_eq!(e.doc.objects, fresh.doc.objects);
    let strip = |p: &[Page]| p.iter().map(|x| x.pageinst.clone()).collect::<Vec<_>>();
    assert_eq!(strip(&e.doc.pages), strip(&fresh.doc.pages));
}

// ---------------------------------------------------------------------- P5-2 text gaps

fn typed_label(e: &mut Engine, s: &str) {
    e.tool_start(&Tool::Text, 0.0, 0.0, &mut NoEval);
    ev(e, ToolEvent::Text(s.into()));
}

fn fnc(e: &mut Engine, name: &str) -> ToolResult {
    e.function(name, -1, &mut NoEval)
}

#[test]
fn text_split_moves_rest_into_new_label() {
    let mut e = blank();
    typed_label(&mut e, "abcd");
    key(&mut e, "Left");
    key(&mut e, "Left");
    let r = fnc(&mut e, "Text Split");
    assert!(r.handled);
    assert_eq!(r.mode, TEXT_MODE);
    let p = parts(&mut e);
    assert_eq!(p.len(), 2);
    assert_eq!(label_text(&p[0]), b"ab".to_vec());
    assert_eq!(label_text(&p[1]), b"cd".to_vec());
    assert!(matches!(
        p[1].as_label().unwrap().string.first(),
        Some(StringPart::Font(_))
    ));
    // the second label keeps its place: to the right of the first
    assert!(p[1].as_label().unwrap().position.x > p[0].as_label().unwrap().position.x);
    let r = key(&mut e, "Return");
    assert!(r.committed);
    assert_eq!(parts(&mut e).len(), 2);
    assert_eq!(undo_len(&e), 1);
    assert!(e.undo());
    assert!(parts(&mut e).is_empty());
}

/// A page whose object has string parameter "p" = "xy", and a label "a<p>b".
fn param_label(e: &mut Engine) -> usize {
    let o = e.top_obj().unwrap();
    e.doc.obj_mut(o).unwrap().params.push(OParam {
        key: "p".into(),
        which: P_SUBSTRING,
        value: ParamValue::String(vec![StringPart::Text(b"xy".to_vec()), StringPart::ParamEnd]),
    });
    let el = e.new_label(
        vec![
            StringPart::Text(b"a".to_vec()),
            StringPart::ParamStart("p".into()),
            StringPart::Text(b"b".to_vec()),
        ],
        0,
        Point::new(0, 0),
    );
    e.push_part(o, el).1
}

fn param_value(e: &mut Engine) -> Vec<StringPart> {
    let o = e.top_obj().unwrap();
    match &e.doc.obj(o).unwrap().params[0].value {
        ParamValue::String(v) => v.clone(),
        _ => Vec::new(),
    }
}

#[test]
fn typing_inside_parameter_text_edits_the_parameter() {
    let mut e = blank();
    let li = param_label(&mut e);
    let before = snapshot(&e);
    e.sel = vec![li];
    let r = e.tool_start(&Tool::Edit, 2.0, 5.0, &mut NoEval);
    assert_eq!(r.mode, ETEXT_MODE);
    key(&mut e, "Home");
    for _ in 0..3 {
        key(&mut e, "Right");
    }
    // positions: font 0, a 1, <p 2, x 3, y 4, > 5, b 6
    let r = e.tool_preview(&mut NoEval);
    let tc = r.text_cursor.unwrap();
    assert_eq!(tc.pos, 4);
    assert!(tc.in_param);
    assert_eq!(tc.part, Some(2));
    assert_eq!(tc.offset, 1);
    let line = tc.line.unwrap();
    assert!(line[1].y > line[0].y);
    ev(&mut e, ToolEvent::Text("Z".into()));
    let tc2 = e.tool_preview(&mut NoEval).text_cursor.unwrap();
    assert!(tc2.line.unwrap()[0].x > line[0].x);
    let r = key(&mut e, "Return");
    assert!(r.committed);
    assert_eq!(
        param_value(&mut e),
        vec![StringPart::Text(b"xZy".to_vec()), StringPart::ParamEnd]
    );
    // the label itself is unchanged
    let l = parts(&mut e)[li].as_label().unwrap().string.clone();
    assert_eq!(l.len(), 4);
    assert_eq!(undo_len(&e), 1);
    assert!(e.undo());
    assert_eq!(snapshot(&e), before);
}

#[test]
fn text_delete_param_unparameterizes() {
    let mut e = blank();
    let li = param_label(&mut e);
    e.sel = vec![li];
    e.tool_start(&Tool::Edit, 2.0, 5.0, &mut NoEval);
    key(&mut e, "Home");
    key(&mut e, "Right");
    key(&mut e, "Right"); // just after the parameter start
    let r = fnc(&mut e, "Text Delete Param");
    assert!(r.handled);
    key(&mut e, "Return");
    let l = parts(&mut e)[li].as_label().unwrap().string.clone();
    assert_eq!(l.len(), 2);
    assert_eq!(l[1], StringPart::Text(b"axyb".to_vec()));
    // cancel leaves the parameter in place
    let mut e = blank();
    let li = param_label(&mut e);
    let before = snapshot(&e);
    e.sel = vec![li];
    e.tool_start(&Tool::Edit, 2.0, 5.0, &mut NoEval);
    key(&mut e, "Home");
    key(&mut e, "Right");
    key(&mut e, "Right");
    fnc(&mut e, "Text Delete Param");
    key(&mut e, "Escape");
    assert_eq!(snapshot(&e), before);
}

#[test]
fn font_changes_in_text_mode() {
    let mut e = blank();
    typed_label(&mut e, "ab");
    let f0 = e.settings.psfont;
    let r = fnc(&mut e, "Boldfont");
    assert!(r.handled);
    let p = parts(&mut e);
    let fonts: Vec<i32> = p[0]
        .as_label()
        .unwrap()
        .string
        .iter()
        .filter_map(|s| match s {
            StringPart::Font(f) => Some(*f),
            _ => None,
        })
        .collect();
    assert_eq!(fonts.len(), 2);
    let bold = fonts[1] as usize;
    assert_ne!(bold, f0);
    assert_eq!(e.doc.fonts[bold].flags & 3, 1);
    assert_eq!(e.doc.fonts[bold].family, e.doc.fonts[f0].family);
    // right after a font change, another change replaces it
    fnc(&mut e, "Italicfont");
    let p = parts(&mut e);
    let n = p[0]
        .as_label()
        .unwrap()
        .string
        .iter()
        .filter(|s| matches!(s, StringPart::Font(_)))
        .count();
    assert_eq!(n, 2);
    // next family
    let r = e.function("Nextfont", 1000, &mut NoEval);
    assert!(r.handled);
    key(&mut e, "Return");
    assert_eq!(undo_len(&e), 1);
    // outside the text modes (a menu, not a key): the leading font of the selection
    e.sel = vec![0];
    assert!(e.change_font(FontChange::Style(1), &mut NoEval));
    let l = parts(&mut e)[0].as_label().unwrap().string.clone();
    assert!(matches!(l[0], StringPart::Font(f) if e.doc.fonts[f as usize].flags & 3 == 1));
    // nothing selected and no label at the pointer: the default font
    e.sel.clear();
    e.cursor = Point::new(5000, 5000);
    e.save = e.cursor;
    assert!(e.change_font(FontChange::Style(2), &mut NoEval));
    assert_eq!(e.doc.fonts[e.settings.psfont].flags & 3, 2);
}

#[test]
fn special_character_chooser_request_and_answer() {
    let mut e = blank();
    typed_label(&mut e, "a");
    let r = fnc(&mut e, "Special");
    assert!(r.handled);
    assert_eq!(r.mode, FONTCAT_MODE);
    let req = r.requests.iter().find(|q| q.function == "Special").unwrap();
    assert_eq!(req.value as usize, e.settings.psfont);
    assert_eq!(e.special_pending(), Some(e.settings.psfont as i32));
    // the cursor stays visible while the chooser is open
    assert!(r.preview.text_cursor.is_some());
    assert!(e.special_char(Some(0xa9), &mut NoEval));
    assert_eq!(e.eventmode, TEXT_MODE);
    assert_eq!(e.special_pending(), None);
    // closing the chooser without a choice
    fnc(&mut e, "Special");
    let r = ev(&mut e, ToolEvent::Cancel);
    assert_eq!(r.mode, TEXT_MODE);
    key(&mut e, "Return");
    assert_eq!(label_text(&parts(&mut e)[0]), vec![b'a', 0xa9]);
    assert_eq!(undo_len(&e), 1);
}

// ---------------------------------------------------------------------- P5-2: selection, attach

/// Draw a two-point wire.
fn wire(e: &mut Engine, a: (f64, f64), b: (f64, f64)) {
    e.tool_start(&Tool::Wire, a.0, a.1, &mut NoEval);
    motion(e, b.0, b.1);
    let r = click(e, b.0, b.1, 2);
    assert_eq!(r.mode, NORMAL_MODE);
}

#[test]
fn area_selection_keeps_point_subsets_for_edit() {
    let mut e = blank();
    e.settings.boxedit = 0; // no manhattan constraints on the wire ends
                            // two wires; the box catches the right end of the first and the left end of the
                            // second
    wire(&mut e, (0.0, 0.0), (96.0, 0.0));
    wire(&mut e, (112.0, 0.0), (208.0, 0.0));
    let p = parts(&mut e);
    assert_eq!(poly_points(&p[0]), vec![(0, 0), (96, 0)]);
    assert_eq!(poly_points(&p[1]), vec![(112, 0), (208, 0)]);
    let h = undo_len(&e);
    // select box around x 80..128
    e.tool_start(&Tool::SelectArea, 80.0, -20.0, &mut NoEval);
    motion(&mut e, 128.0, 20.0);
    ev(&mut e, ToolEvent::Finish);
    assert_eq!(e.sel.len(), 2);
    // edit at the first wire's end: both selected ends move, nothing else
    let r = e.tool_start(&Tool::Edit, 96.0, 0.0, &mut NoEval);
    assert_eq!(r.mode, EPOLY_MODE);
    motion(&mut e, 96.0, 32.0);
    let r = ev(&mut e, ToolEvent::Finish);
    assert_eq!(r.mode, NORMAL_MODE);
    let p = parts(&mut e);
    assert_eq!(poly_points(&p[0]), vec![(0, 0), (96, 32)]);
    assert_eq!(poly_points(&p[1]), vec![(112, 32), (208, 0)]);
    assert_eq!(undo_len(&e), h + 1);
}

#[test]
fn area_selection_of_label_text_and_justified_padding() {
    let mut e = blank();
    typed_label(&mut e, "abcdef");
    key(&mut e, "Return");
    // a box over the left part of the text selects the label and its first characters
    e.tool_start(&Tool::SelectArea, -10.0, -10.0, &mut NoEval);
    motion(&mut e, 22.0, 40.0);
    ev(&mut e, ToolEvent::Finish);
    assert_eq!(e.sel, vec![0]);
    assert!(e.textend >= 1, "{} {}", e.textend, e.textpos);
    assert!(e.textpos > e.textend && e.textpos < 7);
    // justified text: the padding moves short lines; the box test follows it
    let mut e = blank();
    let mut el = e.new_label(
        vec![
            StringPart::Text(b"wwwwwwww".to_vec()),
            StringPart::Return(0),
            StringPart::Text(b"i".to_vec()),
        ],
        0,
        Point::new(0, 0),
    );
    if let Kind::Label(l) = &mut el.kind {
        l.anchor = JUSTIFYRIGHT;
    }
    let o = e.top_obj().unwrap();
    e.push_part(o, el);
    let parts0: Vec<StringPart> = parts(&mut e)[0].as_label().unwrap().string.clone();
    let (pad, line) = super::text::line_padding(&e.doc, &parts0, 11);
    assert_eq!(line, 1);
    let pad = pad.unwrap();
    assert_eq!(pad.len(), 2);
    assert_eq!(pad[0], 0);
    assert!(pad[1] > 0);
    // As in C, a character's test point uses the widest line so far (`maxwidth`) plus
    // the line's padding; the label is anchored at the baseline of its last line.
    let w = rxc_text::ulength_parts(&e.doc, &parts0).maxwidth;
    let x = (w + pad[1]) as f64;
    e.tool_start(&Tool::SelectArea, x - 4.0, 10.0, &mut NoEval);
    motion(&mut e, x + 4.0, 30.0);
    ev(&mut e, ToolEvent::Finish);
    assert_eq!(e.sel, vec![0]);
    assert!(e.textend >= 9);
    // without the padding, the same box misses
    e.unselect_all();
    if let Some(Kind::Label(l)) = e.top_part_mut(0).map(|x| &mut x.kind) {
        l.anchor = 0;
    }
    e.tool_start(&Tool::SelectArea, x - 4.0, 10.0, &mut NoEval);
    motion(&mut e, x + 4.0, 30.0);
    ev(&mut e, ToolEvent::Finish);
    assert!(e.sel.is_empty());
}

#[test]
fn attach_wire_to_polygon_and_move_attached() {
    let mut e = blank();
    // a horizontal wire to attach to
    wire(&mut e, (0.0, 0.0), (320.0, 0.0));
    assert_eq!(parts(&mut e).len(), 1);
    // "Attach" in the normal mode starts a wire on it
    motion(&mut e, 101.0, 7.0);
    let r = fnc(&mut e, "Attach");
    assert!(r.handled);
    assert_eq!(r.mode, WIRE_MODE);
    let p = parts(&mut e);
    assert_eq!(poly_points(&p[1])[0], (101, 0));
    click(&mut e, 101.0, 96.0, 2);
    assert_eq!(parts(&mut e).len(), 2);
    // nothing there
    let mut e2 = blank();
    motion(&mut e2, 0.0, 0.0);
    let r = fnc(&mut e2, "Attach");
    assert!(!r.handled);
    // moving a label attached to the wire keeps it on the wire
    typed_label(&mut e, "x");
    key(&mut e, "Return");
    let li = parts(&mut e).len() - 1;
    e.sel = vec![li];
    motion(&mut e, 0.0, 0.0);
    let r = e.tool_start(&Tool::Move, 0.0, 0.0, &mut NoEval);
    assert_eq!(r.mode, MOVE_MODE);
    motion(&mut e, 200.0, 4.0);
    let r = fnc(&mut e, "Attach");
    assert!(r.handled);
    motion(&mut e, 192.0, 50.0);
    let r = ev(&mut e, ToolEvent::Finish);
    assert_eq!(r.mode, NORMAL_MODE);
    let p = parts(&mut e);
    let l = p[li].as_label().unwrap();
    assert_eq!(l.position, Point::new(192, 0));
    assert!(e.tool.attachto.is_none());
}

#[test]
fn pin_attach_drags_connected_wire_ends() {
    let mut e = blank();
    e.settings.pinattach = true;
    e.tool_start(&Tool::PinLabel, 96.0, 0.0, &mut NoEval);
    ev(&mut e, ToolEvent::Text("a".into()));
    key(&mut e, "Return");
    wire(&mut e, (0.0, 0.0), (96.0, 0.0));
    let before = snapshot(&e);
    e.sel = vec![0];
    e.tool_start(&Tool::Move, 96.0, 0.0, &mut NoEval);
    motion(&mut e, 96.0, 64.0);
    let r = ev(&mut e, ToolEvent::Finish);
    assert!(r.committed);
    let p = parts(&mut e);
    assert_eq!(p[0].as_label().unwrap().position, Point::new(96, 64));
    assert_eq!(poly_points(&p[1]), vec![(0, 0), (96, 64)]);
    // cancel restores both
    assert!(e.undo());
    assert_eq!(snapshot(&e), before);
    e.sel = vec![0];
    e.tool_start(&Tool::Move, 96.0, 0.0, &mut NoEval);
    motion(&mut e, 96.0, 64.0);
    key(&mut e, "Escape");
    assert_eq!(snapshot(&e), before);
}

#[test]
fn parameterize_point_of_edited_wire() {
    let mut e = blank();
    wire(&mut e, (0.0, 0.0), (96.0, 32.0));
    let before = snapshot(&e);
    e.tool_start(&Tool::Edit, 96.0, 32.0, &mut NoEval);
    let r = fnc(&mut e, "Parameterize Point");
    assert!(r.handled);
    let r = ev(&mut e, ToolEvent::Finish);
    assert!(r.committed);
    let o = e.top_obj().unwrap();
    let params = e.doc.obj(o).unwrap().params.clone();
    assert_eq!(params.len(), 2);
    assert_eq!(params[0].key, "p_yps");
    assert_eq!(params[0].value, ParamValue::Int(32));
    assert_eq!(params[1].key, "p_xps");
    assert_eq!(params[1].value, ParamValue::Int(96));
    let w = &parts(&mut e)[0];
    assert_eq!(w.passed.len(), 2);
    assert_eq!(w.passed[0].pointno(), 1);
    assert_eq!(undo_len(&e), 2);
    assert!(e.undo());
    assert_eq!(snapshot(&e), before);
    // not available outside point editing
    assert!(!fnc(&mut e, "Parameterize Point").handled);
}

#[test]
fn exchange_virtual_copy_and_swap() {
    let mut e = blank();
    e.tool_start(&Tool::Box, 0.0, 0.0, &mut NoEval);
    motion(&mut e, 64.0, 64.0);
    click(&mut e, 64.0, 64.0, 1);
    typed_label(&mut e, "t");
    key(&mut e, "Return");
    let p0 = parts(&mut e);
    // two selected: swap their order
    e.sel = vec![0, 1];
    let r = fnc(&mut e, "Exchange");
    assert!(r.handled && r.committed);
    let p = parts(&mut e);
    assert_eq!(p[0], p0[1]);
    assert_eq!(p[1], p0[0]);
    // one selected (the last): to the bottom
    e.sel = vec![1];
    fnc(&mut e, "Exchange");
    assert_eq!(parts(&mut e), p0);
    // nothing to exchange
    e.unselect_all();
    motion(&mut e, 5000.0, 5000.0);
    assert!(!fnc(&mut e, "Exchange").handled);
    // virtual copy of a placed instance into the user library
    e.tool_start(
        &Tool::Place {
            name: "dot".into(),
            copy: false,
        },
        200.0,
        0.0,
        &mut NoEval,
    );
    click(&mut e, 200.0, 0.0, 1);
    let n = parts(&mut e).len();
    let user = e.doc.libs.len() - 1;
    let before = e.doc.libs[user].instlist.len();
    e.sel = vec![n - 1];
    let r = fnc(&mut e, "Virtual Copy");
    assert!(r.handled && r.committed);
    assert_eq!(e.doc.libs[user].instlist.len(), before + 1);
    assert!(e.doc.libs[user].instlist.last().unwrap().1);
    assert!(e.sel.is_empty());
    assert!(e.undo());
    assert_eq!(e.doc.libs[user].instlist.len(), before);
    // swap without a symbol or schematic: nothing
    let r = fnc(&mut e, "Swap");
    assert!(r.handled);
}

#[test]
fn edited_pin_renames_pin_of_the_symbol() {
    let mut e = blank();
    // a schematic page with pin "a" and a symbol object with pin "a"
    e.tool_start(&Tool::PinLabel, 0.0, 0.0, &mut NoEval);
    ev(&mut e, ToolEvent::Text("a".into()));
    key(&mut e, "Return");
    let page = e.top_obj().unwrap();
    let mut sym = Object::new("sym");
    let pin = e.new_label(
        vec![StringPart::Text(b"a".to_vec())],
        LOCAL,
        Point::new(0, 0),
    );
    sym.parts.push(pin.into());
    sym.schemtype = SYMBOL;
    sym.symschem = Some(page);
    let sid = e.doc.add_object(sym);
    e.doc.obj_mut(page).unwrap().symschem = Some(sid);
    e.sel = vec![0];
    e.tool_start(&Tool::Edit, 2.0, 5.0, &mut NoEval);
    key(&mut e, "End");
    ev(&mut e, ToolEvent::Text("b".into()));
    let r = key(&mut e, "Return");
    assert!(r.committed);
    let s = e.doc.obj(sid).unwrap().parts[0]
        .as_label()
        .unwrap()
        .string
        .clone();
    assert_eq!(s.last(), Some(&StringPart::Text(b"ab".to_vec())));
    assert!(e
        .doc
        .log
        .iter()
        .any(|m| m == "Changed corresponding pin in associated symbol"));
    // one undo step for both
    assert!(e.undo());
    let s = e.doc.obj(sid).unwrap().parts[0]
        .as_label()
        .unwrap()
        .string
        .clone();
    assert_eq!(s.last(), Some(&StringPart::Text(b"a".to_vec())));
}

// ---------------------------------------------------------------------- P5-2: catalog

/// The library page of library 0, with the center of each instance part.
fn library0(e: &mut Engine) -> Vec<(usize, Point)> {
    e.library_goto(0, &mut NoEval);
    assert_eq!(e.eventmode, CATALOG_MODE);
    let o = e.top_obj().unwrap();
    e.doc
        .obj(o)
        .unwrap()
        .parts
        .iter()
        .enumerate()
        .filter_map(|(k, el)| {
            el.as_instance().map(|x| {
                let b = x.bbox;
                (
                    k,
                    Point::new(
                        x.position.x + b.lowerleft.x + (b.width / 2) as i16,
                        x.position.y + b.lowerleft.y + (b.height / 2) as i16,
                    ),
                )
            })
        })
        .collect()
}

#[test]
fn catalog_select_duplicate_delete_hide_virtual() {
    let mut e = blank();
    let items = library0(&mut e);
    assert!(items.len() > 3);
    let (_, c) = items[0];
    let obj0 = e.doc.libs[0].instlist[0].0.thisobject;
    let name0 = e.doc.name(obj0).to_string();
    // Select stays in the catalog
    motion(&mut e, c.x as f64, c.y as f64);
    assert!(fnc(&mut e, "Select").handled);
    assert_eq!(e.sel.len(), 1);
    e.unselect_all();
    // virtual copy
    let n = e.doc.libs[0].instlist.len();
    let r = fnc(&mut e, "Library Virtual Copy");
    assert!(r.handled && r.committed);
    assert_eq!(e.doc.libs[0].instlist.len(), n + 1);
    assert!(e.doc.libs[0].instlist[n].1);
    // delete the virtual copy again (one undo step each)
    let items = library0(&mut e);
    let vpart = items.last().unwrap().1;
    motion(&mut e, vpart.x as f64, vpart.y as f64);
    let r = fnc(&mut e, "Library Delete");
    assert!(r.handled);
    assert_eq!(e.doc.libs[0].instlist.len(), n);
    // duplicate
    let nobj = e.doc.libs[0].objects.len();
    motion(&mut e, c.x as f64, c.y as f64);
    let r = fnc(&mut e, "Library Duplicate");
    assert!(r.handled && r.committed);
    assert_eq!(e.doc.libs[0].objects.len(), nobj + 1);
    let dup = *e.doc.libs[0].objects.last().unwrap();
    assert!(e
        .doc
        .name(dup)
        .ends_with(&format!("_{}", name0.rsplit("::").next().unwrap())));
    assert_eq!(
        e.doc.obj(dup).unwrap().parts,
        e.doc.obj(obj0).unwrap().parts
    );
    // hide the copy: nothing uses it
    let items = library0(&mut e);
    let dpart = items.last().unwrap().1;
    motion(&mut e, dpart.x as f64, dpart.y as f64);
    fnc(&mut e, "Library Hide");
    assert!(!e.doc.obj(dup).unwrap().hidden);
    assert!(e
        .doc
        .log
        .iter()
        .any(|m| m == "Cannot hide: no dependencies"));
    // delete the copy: it has no dependencies
    let r = fnc(&mut e, "Library Delete");
    assert!(r.handled);
    assert!(e.doc.obj(dup).unwrap().destroyed);
    assert_eq!(e.doc.libs[0].objects.len(), nobj);
    // undo brings it back
    assert!(e.undo());
    assert!(!e.doc.obj(dup).unwrap().destroyed);
    assert_eq!(e.doc.libs[0].objects.len(), nobj + 1);
}

#[test]
fn catalog_move_within_and_between_libraries() {
    let mut e = blank();
    let items = library0(&mut e);
    let (k2, c2) = items[2];
    let page = e.top_obj().unwrap();
    let third = e.doc.obj(page).unwrap().parts[k2]
        .as_instance()
        .unwrap()
        .thisobject;
    let top = {
        let b = e.doc.obj(page).unwrap().bbox;
        b.lowerleft.y as f64 + b.height as f64 + 100.0
    };
    let before = snapshot(&e);
    let libs_before = e.doc.libs.clone();
    // cancelled move: nothing changes
    motion(&mut e, c2.x as f64, c2.y as f64);
    let r = fnc(&mut e, "Library Move");
    assert_eq!(r.mode, CATMOVE_MODE);
    motion(&mut e, 0.0, top);
    let r = ev(&mut e, ToolEvent::Cancel);
    assert_eq!(r.mode, CATALOG_MODE);
    assert_eq!(e.doc.libs, libs_before);
    assert_eq!(snapshot(&e).0.len(), before.0.len());
    // dropped above the page: moved to the front
    let h = undo_len(&e);
    motion(&mut e, c2.x as f64, c2.y as f64);
    fnc(&mut e, "Library Move");
    motion(&mut e, 0.0, top);
    let r = ev(&mut e, ToolEvent::Finish);
    assert_eq!(r.mode, CATALOG_MODE);
    assert_eq!(e.doc.libs[0].instlist[0].0.thisobject, third);
    assert_eq!(undo_len(&e), h + 1);
    assert!(e.undo());
    assert_eq!(e.doc.libs, libs_before);
    // to another library
    if e.doc.libs.len() < 2 {
        return;
    }
    let items = library0(&mut e);
    let (k0, c0) = items[0];
    let page = e.top_obj().unwrap();
    let first = e.doc.obj(page).unwrap().parts[k0]
        .as_instance()
        .unwrap()
        .thisobject;
    e.unselect_all();
    motion(&mut e, c0.x as f64, c0.y as f64);
    fnc(&mut e, "Library Move");
    let r = fnc(&mut e, "Next Library");
    assert!(r.handled);
    assert_eq!(e.current_library(), Some(1));
    assert_eq!(e.eventmode, CATMOVE_MODE);
    motion(&mut e, 0.0, -100000.0);
    let r = ev(&mut e, ToolEvent::Finish);
    assert_eq!(r.mode, CATALOG_MODE);
    assert!(e.doc.libs[1].objects.contains(&first));
    assert!(!e.doc.libs[0].objects.contains(&first));
    assert!(e.doc.libs[1]
        .instlist
        .iter()
        .any(|(i, _)| i.thisobject == first));
}

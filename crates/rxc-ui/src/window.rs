// SPDX-License-Identifier: MIT
//! Dialog windows as native top-level windows (XCircuit's Tk toplevels): each dialog
//! is an egui immediate viewport with a stable id, drawn in the same pass as the main
//! window so it works on the same [`crate::Core`]. Where the backend cannot open more
//! windows (`Context::embed_viewports`, e.g. headless tests) the dialog is an
//! `egui::Window` inside the main window instead.

use eframe::egui;
use std::hash::Hash;

/// Empty space under a dialog window's content, in points.
const BOTTOM_SPACE: f32 = 4.0;

/// Where a dialog window was last (outer position, inner size), kept for the session.
#[derive(Clone, Copy, Debug)]
struct Placement {
    pos: Option<egui::Pos2>,
    size: egui::Vec2,
}

/// The size to give a window of size `inner` when its content now needs `content`:
/// `None` unless an axis is cut off and the content grew since `last` (so that a window
/// the user made smaller stays so), and never past `cap`.
fn grown(
    content: egui::Vec2,
    inner: egui::Vec2,
    last: egui::Vec2,
    cap: egui::Vec2,
) -> Option<egui::Vec2> {
    let axis = |content: f32, inner: f32, last: f32, cap: f32| {
        let grow = content > inner + 1.0 && content > last + 1.0 && inner < cap;
        if grow {
            content.min(cap)
        } else {
            inner
        }
    };
    let want = egui::vec2(
        axis(content.x, inner.x, last.x, cap.x),
        axis(content.y, inner.y, last.y, cap.y),
    );
    (want != inner && want.x.is_finite() && want.y.is_finite()).then_some(want)
}

/// The least width of a window that shows the whole of `title` beside its icon and its
/// three buttons.
fn title_width(title: &str) -> f32 {
    title.chars().count() as f32 * 8.0 + 190.0
}

fn placement_id(key: &(impl Hash + std::fmt::Debug)) -> egui::Id {
    egui::Id::unique(("rxc-window-placement", egui::Id::unique(key)))
}

/// Show a dialog window titled `title` (initially `size` points) with contents
/// `body`. `key` identifies the window between frames. `open` is cleared when the user
/// closes the window (its close button or the window manager's close).
pub fn host(
    ctx: &egui::Context,
    key: impl Hash + std::fmt::Debug,
    title: &str,
    size: [f32; 2],
    open: &mut bool,
    mut body: impl FnMut(&mut egui::Ui),
) {
    if std::env::var_os("RXC_UI_DEBUG").is_some() {
        eprintln!(
            "rxc-ui: dialog {title:?}: embed_viewports={}",
            ctx.embed_viewports()
        );
    }
    if ctx.embed_viewports() {
        egui::Window::new(title)
            .id(egui::Id::unique(&key))
            .open(open)
            .collapsible(false)
            .resizable(true)
            .default_width(size[0])
            .show(ctx, |ui| body(ui));
        return;
    }
    // Sizes are remembered per title: "Load file" and "Save technology" share a window
    // key (both are file dialogs) but not a size.
    let sized = (egui::Id::unique(&key), egui::Id::unique(title));
    let pid = placement_id(&sized);
    // The size and position are given once, when the window opens (from where it was
    // last time). Feeding the live size back into the builder every frame fights the
    // window system while the user resizes or maximizes it, and the window then shows an
    // unpainted (black) area.
    let sid = placement_id(&("rxc-window-start", sized));
    let now = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    // frames until the window is fitted to its content (first opening this session
    // only; a window the user placed before keeps its size)
    let fid = placement_id(&("rxc-window-fit", sized));
    // the content size last seen while open
    let need = placement_id(&("rxc-window-need", sized));
    let start = match ctx.data(|d| d.get_temp::<(Placement, u64)>(sid)) {
        // still open (shown in the last passes): keep the opening placement
        Some((p, seen)) if now.saturating_sub(seen) <= 2 => p,
        _ => {
            ctx.data_mut(|d| d.remove::<egui::Vec2>(need));
            match ctx.data(|d| d.get_temp::<Placement>(pid)) {
                Some(p) => {
                    ctx.data_mut(|d| d.remove::<u8>(fid));
                    p
                }
                None => {
                    ctx.data_mut(|d| d.insert_temp(fid, 2u8));
                    Placement {
                        pos: None,
                        size: egui::vec2(size[0], size[1]),
                    }
                }
            }
        }
    };
    ctx.data_mut(|d| d.insert_temp(sid, (start, now)));
    let mut b = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size(start.size)
        .with_min_inner_size([title_width(title), 60.0]);
    if let Some(p) = start.pos {
        b = b.with_position(p);
    }
    if let Some(i) = crate::icon::app_icon() {
        b = b.with_icon(i);
    }
    let vid = egui::ViewportId::from_hash_of(&key);
    ctx.show_viewport_immediate(vid, b, |ui, class| {
        if std::env::var_os("RXC_UI_DEBUG").is_some() {
            eprintln!(
                "rxc-ui: dialog {title:?}: embedded window class: {}",
                class == egui::ViewportClass::EmbeddedWindow
            );
        }
        if class == egui::ViewportClass::EmbeddedWindow {
            body(ui);
            return;
        }
        let content = egui::CentralPanel::default()
            .show(ui, |ui| {
                egui::ScrollArea::both()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // content that fills the window leaves the bottom space too
                        let room =
                            ui.available_height() - BOTTOM_SPACE - ui.spacing().item_spacing.y;
                        ui.set_max_height(room.max(0.0));
                        body(ui);
                        // room under the last row, so buttons do not touch the edge
                        ui.add_space(BOTTOM_SPACE);
                    })
                    .content_size
            })
            .inner;
        // fit the window to what it shows (never larger than its default size), once
        // the layout has settled
        if let Some(n) = ui.ctx().data(|d| d.get_temp::<u8>(fid)) {
            if n == 0 {
                // the panel's inner margin (8 on each side)
                let margin = egui::vec2(16.0, 16.0);
                let want = (content + margin)
                    .max(egui::vec2(title_width(title), 60.0))
                    .min(egui::vec2(size[0].max(title_width(title)), size[1]));
                if want.x.is_finite() && want.y.is_finite() {
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::InnerSize(want));
                }
                ui.ctx().data_mut(|d| d.remove::<u8>(fid));
            } else {
                ui.ctx().data_mut(|d| d.insert_temp(fid, n - 1));
                ui.ctx().request_repaint();
            }
        }
        let (close, outer, inner, acted) = ui.ctx().input(|i| {
            let v = i.viewport();
            let acted = i.pointer.any_click()
                || i.events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)));
            (v.close_requested(), v.outer_rect, v.inner_rect, acted)
        });
        // an action here may change the drawing: the main window only repaints on its
        // own input, so ask it to redraw
        if acted {
            ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
        }
        // afterwards the window only grows, when its content does (an error message,
        // another row), so that nothing is cut off
        if let (None, Some(r)) = (ui.ctx().data(|d| d.get_temp::<u8>(fid)), inner) {
            let wanted = content + egui::vec2(16.0, 16.0);
            let cap = ui
                .ctx()
                .input(|i| i.viewport().monitor_size)
                .map_or(egui::vec2(1000.0, 800.0), |m| m - egui::vec2(40.0, 100.0));
            let last = ui
                .ctx()
                .data(|d| d.get_temp::<egui::Vec2>(need))
                .unwrap_or_default();
            if let Some(s) = grown(wanted, r.size(), last, cap) {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::InnerSize(s));
                ui.ctx().request_repaint();
            }
            ui.ctx().data_mut(|d| d.insert_temp(need, wanted));
        }
        if let Some(r) = inner {
            if std::env::var_os("RXC_UI_DEBUG").is_some() {
                let (c, w) = (content + egui::vec2(16.0, 16.0), r.size());
                eprintln!(
                    "rxc-ui: size {title:?} content={:.0}x{:.0} window={:.0}x{:.0}",
                    c.x, c.y, w.x, w.y
                );
            }
            let p = Placement {
                pos: outer.map(|o| o.min),
                size: r.size(),
            };
            ui.ctx().data_mut(|d| d.insert_temp(pid, p));
        }
        if close {
            *open = false;
            ui.ctx().data_mut(|d| {
                d.remove::<(Placement, u64)>(sid);
                d.remove::<u8>(fid);
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{grown, title_width};
    use eframe::egui::vec2;

    #[test]
    fn a_window_is_wide_enough_for_its_title() {
        assert!(title_width("Write All") >= 250.0);
        assert!(title_width("Name of new library page") >= 370.0);
    }

    #[test]
    fn a_window_grows_when_its_content_does() {
        let cap = vec2(1000.0, 800.0);
        let inner = vec2(560.0, 230.0);
        // a row added (an error message, another choice): taller, the width kept
        assert_eq!(
            grown(vec2(560.0, 254.0), inner, inner, cap),
            Some(vec2(560.0, 254.0))
        );
        // opened with a remembered size that is too small
        assert_eq!(
            grown(vec2(296.0, 111.0), vec2(296.0, 87.0), vec2(0.0, 0.0), cap),
            Some(vec2(296.0, 111.0))
        );
        // it fits
        assert_eq!(grown(inner, inner, inner, cap), None);
        assert_eq!(grown(vec2(300.0, 100.0), inner, inner, cap), None);
        // the user made the window smaller than its content: left alone
        let content = vec2(560.0, 254.0);
        assert_eq!(grown(content, vec2(560.0, 150.0), content, cap), None);
        // never larger than the screen allows
        assert_eq!(
            grown(vec2(560.0, 5000.0), inner, inner, cap),
            Some(vec2(560.0, 800.0))
        );
    }
}

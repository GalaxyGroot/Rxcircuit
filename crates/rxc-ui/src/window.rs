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
    let pid = placement_id(&key);
    // The size and position are given once, when the window opens (from where it was
    // last time). Feeding the live size back into the builder every frame fights the
    // window system while the user resizes or maximizes it, and the window then shows an
    // unpainted (black) area.
    let sid = placement_id(&("rxc-window-start", egui::Id::unique(&key)));
    let now = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
    // frames until the window is fitted to its content (first opening this session
    // only; a window the user placed before keeps its size)
    let fid = placement_id(&("rxc-window-fit", egui::Id::unique(&key)));
    let start = match ctx.data(|d| d.get_temp::<(Placement, u64)>(sid)) {
        // still open (shown in the last passes): keep the opening placement
        Some((p, seen)) if now.saturating_sub(seen) <= 2 => p,
        _ => match ctx.data(|d| d.get_temp::<Placement>(pid)) {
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
        },
    };
    ctx.data_mut(|d| d.insert_temp(sid, (start, now)));
    let mut b = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size(start.size)
        .with_min_inner_size([200.0, 60.0]);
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
                    .max(egui::vec2(200.0, 60.0))
                    .min(egui::vec2(size[0], size[1]));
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
        if let Some(r) = inner {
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

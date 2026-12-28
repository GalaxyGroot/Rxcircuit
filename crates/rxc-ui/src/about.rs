// SPDX-License-Identifier: MIT
//! The About menu's windows: About Rxcircuit and the Command Catalog (menu entries and
//! the Tcl commands of the console).

use crate::core::Core;
use crate::dialogs::Outcome;
use crate::menus::{self, Action};
use eframe::egui;
use rxc_mcp::catalog::Catalog;

/// The logo's side, in points.
const LOGO: f32 = 112.0;
const WEBSITE: &str = "https://github.com/GalaxyGroot/Rxcircuit";
const XCIRCUIT: &str = "http://opencircuitdesign.com/xcircuit/";

/// The program's icon, drawn `side` points wide.
pub(crate) fn logo(ui: &mut egui::Ui, side: f32) {
    let id = egui::Id::unique("rxc-help-logo");
    let tex = ui
        .ctx()
        .data(|d| d.get_temp::<egui::TextureHandle>(id))
        .or_else(|| {
            let icon = crate::icon::app_icon()?;
            let size = [icon.width as usize, icon.height as usize];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, &icon.rgba);
            let smooth = egui::TextureOptions {
                mipmap_mode: Some(egui::TextureFilter::Linear),
                ..egui::TextureOptions::LINEAR
            };
            let tex = ui.ctx().load_texture("rxc-logo", image, smooth);
            ui.ctx().data_mut(|d| d.insert_temp(id, tex.clone()));
            Some(tex)
        });
    if let Some(tex) = tex {
        ui.add(egui::Image::new(&tex).fit_to_exact_size(egui::Vec2::splat(side)));
    }
}

/// The contents of About Rxcircuit.
pub(crate) fn about_ui(ui: &mut egui::Ui) -> Outcome {
    let mut out = Outcome::Keep;
    ui.vertical_centered(|ui| {
        ui.add_space(6.0);
        logo(ui, LOGO);
        ui.heading("Rxcircuit");
        ui.label(concat!("Version ", env!("CARGO_PKG_VERSION")));
        ui.label("Schematic capture and circuit drawing: XCircuit rebuilt in Rust");
        ui.add_space(8.0);
        ui.label("Copyright (c) 2026 FutureGroot. MIT License.");
        ui.label(WEBSITE);
        ui.separator();
        ui.strong("Credits");
        ui.label("XCircuit, the original program, was created by R. Timothy Edwards.");
        ui.label(
            "Rxcircuit is a port of it, released with the permission of its copyright holders.",
        );
        ui.label(XCIRCUIT);
        ui.add_space(4.0);
        ui.weak("The bundled symbol libraries and fonts keep their own notices.");
        ui.add_space(8.0);
        if ui.button("Close").clicked() {
            out = Outcome::Close;
        }
    });
    out
}

/// One line of the Command Catalog.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    /// A menu entry; else a Tcl command.
    pub menu: bool,
    pub name: String,
    pub keys: String,
    /// What it does (a command), or the Tcl it runs (a menu entry).
    pub text: String,
    /// Titled paragraphs.
    pub detail: Vec<(&'static str, String)>,
    /// What to type in the console, if it can be typed.
    pub tcl: Option<String>,
    search: String,
}

/// The Command Catalog window: the commands at the left, the selected one at the right.
#[derive(Clone, Debug, Default)]
pub struct CatalogDlg {
    pub query: String,
    /// `Some(true)`: menu entries only; `Some(false)`: Tcl commands only.
    pub only: Option<bool>,
    rows: Vec<Row>,
    /// Indices into `rows` of what matches, best first.
    hits: Vec<usize>,
    selected: Option<usize>,
    /// What `hits` belongs to.
    searched: Option<(String, Option<bool>)>,
    /// Scroll the list to the selected row.
    follow: bool,
    /// The widths the user dragged the list to: all or menu commands, Tcl commands.
    widths: [Option<f32>; 2],
    /// The search field had the keyboard once.
    focused: bool,
}

fn row(
    menu: bool,
    name: &str,
    keys: String,
    text: &str,
    detail: Vec<(&'static str, String)>,
    tcl: Option<String>,
) -> Row {
    Row {
        menu,
        search: std::iter::once(format!("{name} {keys} {text}"))
            .chain(detail.iter().map(|(_, t)| t.clone()))
            .collect::<Vec<_>>()
            .join("\n")
            .to_lowercase(),
        name: name.to_string(),
        keys,
        text: text.to_string(),
        detail,
        tcl,
    }
}

/// The window's menu entries, then the Tcl commands.
pub(crate) fn catalog(core: &Core) -> CatalogDlg {
    let mut rows = Vec::new();
    for e in menus::entries_with(&core.font_menus()) {
        let function = menus::engine_function(&e.path);
        let mut keys = function.map(|f| core.function_keys(f)).unwrap_or_default();
        for k in &e.keys {
            if !keys.contains(k) {
                keys.push(k.clone());
            }
        }
        let keys: Vec<String> = keys.iter().map(|k| menus::pretty_key(k)).collect();
        let tcl = match (&e.action, function) {
            (Action::Tcl(t), _) => Some(t.clone()),
            (Action::Ui(crate::core::UiCmd::InConsole(t)), _) => Some(t.to_string()),
            (_, None) => None,
            (_, Some(f)) => Some(format!("xcircuit::action {}", crate::core::tcl_quote(f))),
        };
        let text = tcl.clone().unwrap_or_default();
        let detail = match &tcl {
            Some(t) => vec![("In the console", t.clone())],
            None => vec![("Note", "Only in the menu.".to_string())],
        };
        rows.push(row(true, &e.path, keys.join(", "), &text, detail, tcl));
    }
    let cat = Catalog::embedded().unwrap_or_default();
    for e in cat.kind("commands") {
        let name = e.name.strip_prefix("xcircuit::").unwrap_or(&e.name);
        let mut detail = Vec::new();
        if let Some(u) = e.field("usage").filter(|u| !u.is_empty()) {
            detail.push(("Usage", u.to_string()));
        }
        let options = e.list("options");
        if !options.is_empty() {
            detail.push(("Options", options.join("  ")));
        }
        let d = e.field("description").unwrap_or_default();
        detail.insert(0, ("What it does", d.to_string()));
        let tcl = Some(name.to_string());
        rows.push(row(false, name, String::new(), d, detail, tcl));
    }
    CatalogDlg {
        rows,
        ..CatalogDlg::default()
    }
}

impl CatalogDlg {
    /// The rows that hold every word of the query, best first: the name, then what it
    /// does, then the rest.
    pub(crate) fn search(&self) -> Vec<usize> {
        let query = self.query.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut hits: Vec<(usize, usize)> = Vec::new();
        for (i, r) in self.rows.iter().enumerate() {
            if self.only.is_some_and(|m| m != r.menu) {
                continue;
            }
            let name = r.name.to_lowercase();
            let label = name.rsplit(" > ").next().unwrap_or(&name).to_string();
            let text = r.text.to_lowercase();
            let score = |w: &&str| {
                Some(if name == *w || label == *w {
                    0
                } else if label.starts_with(w) {
                    1
                } else if name.contains(w) {
                    2
                } else if text.contains(w) {
                    4
                } else if r.search.contains(w) {
                    12
                } else {
                    return None;
                })
            };
            if let Some(n) = words.iter().map(score).sum::<Option<usize>>() {
                hits.push((n, i));
            }
        }
        // rows with the same score keep their order: menus first
        hits.sort_unstable();
        hits.into_iter().map(|(_, i)| i).collect()
    }

    /// Search again if the query changed, and select the best match.
    fn update(&mut self) {
        let now = (self.query.clone(), self.only);
        if self.searched.as_ref() != Some(&now) {
            self.hits = self.search();
            self.selected = self.hits.first().copied();
            self.follow = true;
            self.searched = Some(now);
        }
    }

    /// Move the selection up or down the list.
    fn step(&mut self, down: bool) {
        let at = self.hits.iter().position(|h| Some(*h) == self.selected);
        let to = match at {
            Some(i) if down => i + 1,
            Some(i) => i.saturating_sub(1),
            None => 0,
        };
        if let Some(h) = self.hits.get(to) {
            self.selected = Some(*h);
            self.follow = true;
        }
    }

    #[cfg(test)]
    pub(crate) fn widths(&self) -> [Option<f32>; 2] {
        self.widths
    }

    pub(crate) fn row(&self, i: usize) -> Option<&Row> {
        self.rows.get(i)
    }
}

/// What a button of the catalog does after the window is drawn.
pub(crate) enum Chosen {
    Menu(String),
    Type(String),
}

/// The width of the list of commands: menu entries have long names, Tcl commands short ones.
const LIST: f32 = 330.0;
const LIST_TCL: f32 = 150.0;
const LIST_MIN: f32 = 100.0;

/// The contents of the Command Catalog.
pub(crate) fn catalog_ui(ui: &mut egui::Ui, d: &mut CatalogDlg) -> Option<Chosen> {
    let mut chosen = None;
    let (up, down, enter) = ui.input_mut(|i| {
        (
            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
            i.key_pressed(egui::Key::Enter),
        )
    });
    if up || down {
        d.step(down);
    }
    ui.horizontal(|ui| {
        let r = ui.add(
            egui::TextEdit::singleline(&mut d.query)
                .hint_text("What do you want to do? For example: netlist, rotate, grid")
                .desired_width((ui.available_width() - 430.0).max(160.0)),
        );
        if !std::mem::replace(&mut d.focused, true) {
            r.request_focus();
        }
        if enter && r.lost_focus() {
            chosen = d.selected.and_then(|i| d.row(i)).map(|r| match &r.tcl {
                Some(t) => Chosen::Type(t.clone()),
                None => Chosen::Menu(r.name.clone()),
            });
        }
        for (label, only) in [
            ("All", None),
            ("Menu commands", Some(true)),
            ("Tcl commands", Some(false)),
        ] {
            ui.selectable_value(&mut d.only, only, label);
        }
        d.update();
        ui.weak(format!("{} found", d.hits.len()));
    });
    ui.add_space(4.0);
    let height = ui.available_height();
    let tcl = d.only == Some(false);
    let [wide, narrow] = &mut d.widths;
    let (own, start) = if tcl {
        (narrow, LIST_TCL)
    } else {
        (wide, LIST)
    };
    // both sides keep some room, also in a small window
    let most = (ui.available_width() - 220.0).max(LIST_MIN);
    let width = own.unwrap_or(start).clamp(LIST_MIN, most);
    if let Some(dx) = divider(ui, width, height) {
        *own = dx.map(|dx| (width + dx).clamp(LIST_MIN, most));
    }
    ui.horizontal_top(|ui| {
        let layout = egui::Layout::top_down(egui::Align::Min);
        ui.allocate_ui_with_layout(egui::vec2(width, height), layout, |ui| {
            list(ui, d);
        });
        ui.separator();
        ui.vertical(|ui| match d.selected.and_then(|i| d.row(i)) {
            Some(r) => {
                if let Some(c) = detail(ui, r) {
                    chosen = Some(c);
                }
            }
            None => {
                ui.weak("No command matches. Try one word, such as \"label\".");
            }
        });
    });
    chosen
}

/// The line between the list and the explanation, `width` from the left: how far it was
/// dragged, or `Some(None)` after a double click, which brings back the first width.
fn divider(ui: &mut egui::Ui, width: f32, height: f32) -> Option<Option<f32>> {
    let gap = ui.spacing().item_spacing.x;
    let at = ui.cursor().min + egui::vec2(width + gap, 0.0);
    let grab = egui::Rect::from_min_size(at, egui::vec2(6.0, height)).expand2(egui::vec2(2.0, 0.0));
    let r = ui
        .interact(
            grab,
            ui.scope_id().with("rxc-catalog-divider"),
            egui::Sense::click_and_drag(),
        )
        .on_hover_and_drag_cursor(egui::CursorIcon::ResizeHorizontal);
    if r.hovered() || r.dragged() {
        let stroke = ui.style().interact(&r).fg_stroke;
        ui.painter().vline(at.x + 3.0, grab.y_range(), stroke);
    }
    if r.double_clicked() {
        Some(None)
    } else if r.dragged() {
        Some(Some(r.drag_delta().x))
    } else {
        None
    }
}

fn list(ui: &mut egui::Ui, d: &mut CatalogDlg) {
    let line = ui.spacing().interact_size.y;
    let step = line + ui.spacing().item_spacing.y;
    let mut area = egui::ScrollArea::vertical()
        .id_salt("rxc-catalog-list")
        .auto_shrink([false, false]);
    if std::mem::take(&mut d.follow) {
        // only the rows in view are drawn: go to the selected one by its place
        let at = d.hits.iter().position(|h| Some(*h) == d.selected);
        let top = at.unwrap_or(0) as f32 * step;
        let id = ui.make_persistent_id("rxc-catalog-top");
        let old: f32 = ui.data(|m| m.get_temp(id)).unwrap_or(0.0);
        let page = (ui.available_height() - step).max(step);
        let new = old.clamp((top - page + step).max(0.0), top.max(0.0));
        area = area.vertical_scroll_offset(new);
    }
    let out = area.show_rows(ui, line, d.hits.len(), |ui, range| {
        let mut clicked = None;
        for &i in d.hits.get(range).unwrap_or_default() {
            let Some(r) = d.rows.get(i) else { continue };
            let mut t = egui::RichText::new(&r.name);
            if !r.menu {
                t = t.monospace();
            }
            let label = egui::Button::selectable(d.selected == Some(i), t).truncate();
            if ui.add(label).clicked() {
                clicked = Some(i);
            }
        }
        clicked
    });
    let id = ui.make_persistent_id("rxc-catalog-top");
    ui.data_mut(|m| m.insert_temp(id, out.state.clamped_offset().y));
    if out.inner.is_some() {
        d.selected = out.inner;
    }
}

/// The selected command: buttons, keys, what it does.
fn detail(ui: &mut egui::Ui, r: &Row) -> Option<Chosen> {
    let mut chosen = None;
    let label = r.name.rsplit(" > ").next().unwrap_or(&r.name);
    ui.heading(label);
    ui.weak(if r.menu {
        format!("Menu: {}", r.name)
    } else {
        "Tcl command, for the console and scripts".to_string()
    });
    ui.horizontal(|ui| {
        if r.menu
            && ui
                .button("Run")
                .on_hover_text("The same as choosing it in the menu")
                .clicked()
        {
            chosen = Some(Chosen::Menu(r.name.clone()));
        }
        if let Some(t) = &r.tcl {
            if ui
                .button("Put in Console")
                .on_hover_text("Write the command on the console's command line, ready to finish")
                .clicked()
            {
                chosen = Some(Chosen::Type(t.clone()));
            }
        }
    });
    ui.separator();
    egui::ScrollArea::vertical()
        .id_salt(("rxc-catalog-detail", &r.name))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if !r.keys.is_empty() {
                ui.strong("Keys");
                ui.label(&r.keys);
                ui.add_space(6.0);
            }
            for (title, text) in &r.detail {
                ui.strong(*title);
                let mut t = egui::RichText::new(text);
                if matches!(*title, "Usage" | "In the console" | "Options") {
                    t = t.monospace();
                }
                ui.add(egui::Label::new(t).wrap().selectable(true));
                ui.add_space(6.0);
            }
        });
    chosen
}

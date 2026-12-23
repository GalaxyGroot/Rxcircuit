// SPDX-License-Identifier: MIT
//! What tkcon has beyond line editing: the right-click menu, find, saving the output,
//! loading a script, and the matching of braces and quotes.

use super::{scrollback_text, LineKind};
use crate::core::Core;
use eframe::egui;

/// A search of the scrollback (Ctrl+Shift+F, or the menu's "Find…").
#[derive(Clone, Debug, Default)]
pub struct Find {
    pub query: String,
    /// The line found.
    pub hit: Option<usize>,
    /// Give the search field the keyboard on the next frame.
    pub(super) focus: bool,
    /// Scroll to the line found on the next frame.
    pub(super) scroll: bool,
}

/// The line containing `query` (case ignored) after `from`, going towards older lines
/// (`older`) or newer ones, wrapping around.
pub fn find_line(
    lines: &[(LineKind, String)],
    query: &str,
    from: Option<usize>,
    older: bool,
) -> Option<usize> {
    let q = query.to_lowercase();
    let n = lines.len();
    if q.is_empty() || n == 0 {
        return None;
    }
    let start = from.unwrap_or(if older { 0 } else { n - 1 });
    (1..=n)
        .map(|k| {
            if older {
                (start + n - k) % n
            } else {
                (start + k) % n
            }
        })
        .find(|&i| {
            lines
                .get(i)
                .is_some_and(|(_, l)| l.to_lowercase().contains(&q))
        })
}

/// The pair of braces, brackets, parentheses or quotes the character before `cursor`
/// closes or opens, as byte offsets.
pub fn matching(s: &str, cursor: usize) -> Option<(usize, usize)> {
    let at = s.get(..cursor)?.char_indices().next_back()?.0;
    let mut open: Vec<(char, usize)> = Vec::new();
    let mut quote: Option<usize> = None;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if std::mem::take(&mut escaped) {
            continue;
        }
        let pair = match c {
            '\\' => {
                escaped = true;
                None
            }
            '{' | '[' | '(' => {
                open.push((c, i));
                None
            }
            '}' | ']' | ')' => {
                let want = match c {
                    '}' => '{',
                    ']' => '[',
                    _ => '(',
                };
                match open.last() {
                    Some(&(o, a)) if o == want => {
                        open.pop();
                        Some((a, i))
                    }
                    _ => None,
                }
            }
            '"' => match quote.take() {
                Some(a) => Some((a, i)),
                None => {
                    quote = Some(i);
                    None
                }
            },
            _ => None,
        };
        if let Some((a, b)) = pair {
            if a == at || b == at {
                return Some((a, b));
            }
        }
    }
    None
}

/// The right-click menu.
pub(super) fn menu(ui: &mut egui::Ui, core: &mut Core) {
    let has_input = core.console.selected_text().is_some();
    let ctx = ui.ctx().clone();
    if ui.button("Cut").clicked() {
        if has_input {
            if let Some(t) = core.console.cut() {
                ctx.copy_text(t);
            }
        }
        ui.close();
    }
    let copy = ui.button("Copy");
    core.console.copy_at = Some(copy.rect);
    if copy.clicked() {
        // selected output was copied when the button went down (see `body`)
        if let Some(t) = core.console.selected_text() {
            ctx.copy_text(t);
        }
        ui.close();
    }
    if ui.button("Paste").clicked() {
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        ui.close();
    }
    ui.separator();
    if ui.button("Find…").clicked() {
        core.console.open_find();
        ui.close();
    }
    if ui.button("Copy All").clicked() {
        ctx.copy_text(scrollback_text(&core.console));
        ui.close();
    }
    if ui.button("Save Output…").clicked() {
        ui.close();
        save_output(core);
    }
    if ui.button("Load Script…").clicked() {
        ui.close();
        load_script(core);
    }
    ui.separator();
    if ui.button("Clear").clicked() {
        core.console.lines.clear();
        ui.close();
    }
}

/// Write the scrollback to a file chosen with the system's chooser.
fn save_output(core: &mut Core) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = rfd::FileDialog::new()
        .set_title("Save console output")
        .set_file_name("console.txt")
        .save_file()
    {
        let text = scrollback_text(&core.console);
        if let Err(e) = std::fs::write(&path, text) {
            core.console
                .message(&format!("cannot write {}: {e}", path.display()));
        }
    }
}

/// `source` a file chosen with the system's chooser.
fn load_script(core: &mut Core) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = rfd::FileDialog::new()
        .set_title("Load script")
        .add_filter("Tcl scripts", &["tcl", "xcircuitrc"])
        .add_filter("All files", &["*"])
        .pick_file()
    {
        core.console.input =
            crate::dialogs::fill("source %v", &path.to_string_lossy().replace('\\', "/"));
        super::submit(core);
    }
}

/// The search bar above the output, while a search is open.
pub(super) fn find_bar(ui: &mut egui::Ui, core: &mut Core) {
    let Some(mut find) = core.console.find.take() else {
        return;
    };
    let mut keep = true;
    ui.horizontal(|ui| {
        ui.label("Find:");
        let field = ui.add(egui::TextEdit::singleline(&mut find.query).desired_width(220.0));
        if std::mem::take(&mut find.focus) {
            field.request_focus();
        }
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let mut step = None;
        if field.changed() {
            find.hit = None;
            step = Some(true);
        }
        if ui.button("Older").clicked() || entered {
            step = Some(true);
        }
        if ui.button("Newer").clicked() {
            step = Some(false);
        }
        if let Some(older) = step {
            find.hit = find_line(&core.console.lines, &find.query, find.hit, older);
            find.scroll = true;
        }
        if entered {
            field.request_focus();
        }
        if find.hit.is_none() && !find.query.is_empty() {
            ui.weak("not found");
        }
        if ui.button("Close").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            keep = false;
        }
    });
    if keep {
        core.console.find = Some(find);
    } else {
        core.console.focus = true;
    }
}

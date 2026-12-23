// SPDX-License-Identifier: MIT
//! Prompt themes (oh-my-posh, Starship, ...) draw icons that the built-in monospace font
//! lacks. An installed Nerd Font supplies the missing characters; all others keep their
//! usual look. Without one, the icons show as boxes.

use eframe::egui;
use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
use std::path::{Path, PathBuf};

/// The largest font file read.
const MAX_FONT_BYTES: u64 = 32 << 20;
/// How deep and how many directory entries the search goes.
const MAX_DEPTH: u32 = 3;
const MAX_ENTRIES: usize = 20_000;

/// The user's and the system's font directories.
fn font_dirs() -> Vec<PathBuf> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let mut out = Vec::new();
    if cfg!(windows) {
        out.extend(env("LOCALAPPDATA").map(|d| d.join("Microsoft/Windows/Fonts")));
        out.extend(env("SystemRoot").map(|d| d.join("Fonts")));
    } else if cfg!(target_os = "macos") {
        out.extend(env("HOME").map(|d| d.join("Library/Fonts")));
        out.push("/Library/Fonts".into());
    } else {
        out.extend(env("HOME").map(|d| d.join(".local/share/fonts")));
        out.push("/usr/local/share/fonts".into());
        out.push("/usr/share/fonts".into());
    }
    out
}

/// How well a font file of this name suits the terminal (lower is better); `None` if
/// it is no Nerd Font.
fn rank(name: &str) -> Option<u8> {
    let n = name.to_ascii_lowercase();
    let stem = n.strip_suffix(".ttf")?;
    if stem.contains("italic") || stem.contains("bold") || stem.contains("light") {
        return None;
    }
    if stem == "cascadiamononf" {
        Some(0)
    } else if stem == "cascadiacodenf" {
        Some(1)
    } else if !stem.contains("nerdfont") {
        None
    } else if stem.contains("mono") && stem.ends_with("regular") {
        Some(2)
    } else if stem.ends_with("regular") {
        Some(3)
    } else {
        None
    }
}

fn search(dir: &Path, depth: u32, seen: &mut usize, best: &mut Option<(u8, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        *seen += 1;
        if *seen > MAX_ENTRIES {
            return;
        }
        let path = e.path();
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            if depth < MAX_DEPTH {
                search(&path, depth + 1, seen, best);
            }
        } else if let Some(r) = e.file_name().to_str().and_then(rank) {
            // the same answer whatever order the directory lists in
            let better = match best {
                Some((br, bp)) => (r, &path) < (*br, bp),
                None => true,
            };
            if better {
                *best = Some((r, path));
            }
        }
    }
}

/// The installed Nerd Font to take the icons from.
fn find() -> Option<PathBuf> {
    let mut best = None;
    let mut seen = 0;
    for d in font_dirs() {
        search(&d, 0, &mut seen, &mut best);
    }
    best.map(|(_, p)| p)
}

/// A TrueType file's bytes (egui stops the program on a file that is no font).
fn read(path: &Path) -> Option<Vec<u8>> {
    let len = std::fs::metadata(path).ok()?.len();
    if len > MAX_FONT_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    bytes.starts_with(&[0, 1, 0, 0]).then_some(bytes)
}

/// Add the font as the last resort of the monospace family, once per program.
pub(super) fn add_once(ctx: &egui::Context) {
    let done = egui::Id::unique("rxc-terminal-symbols");
    if ctx.data(|d| d.get_temp::<bool>(done)).is_some() {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(done, true));
    let Some(bytes) = find().and_then(|p| read(&p)) else {
        return;
    };
    ctx.add_font(FontInsert::new(
        "rxc-terminal-symbols",
        egui::FontData::from_owned(bytes),
        vec![InsertFontFamily {
            family: egui::FontFamily::Monospace,
            priority: FontPriority::Lowest,
        }],
    ));
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nerd_fonts_are_preferred_by_name() {
        assert_eq!(rank("CascadiaMonoNF.ttf"), Some(0));
        assert_eq!(rank("JetBrainsMonoNerdFontMono-Regular.ttf"), Some(2));
        assert_eq!(rank("HackNerdFont-Regular.ttf"), Some(3));
        assert_eq!(rank("CascadiaMonoNFItalic.ttf"), None);
        assert_eq!(rank("arial.ttf"), None);
        assert_eq!(rank("INFROMAN.TTF"), None);
    }

    /// Passes without doing anything where no Nerd Font is installed.
    #[test]
    fn an_installed_nerd_font_supplies_the_icons() {
        if find().is_none() {
            return;
        }
        let ctx = egui::Context::default();
        let font = egui::FontId::monospace(13.0);
        let icons = "\u{e0b0}\u{f07b}\u{e0a0}";
        let has = |ctx: &egui::Context| ctx.fonts_mut(|f| f.has_glyphs(&font, icons));
        for _ in 0..2 {
            let mut out = ctx.run_ui(Default::default(), |ui| add_once(ui.ctx()));
            out.textures_delta.clear();
        }
        assert!(has(&ctx));
    }
}

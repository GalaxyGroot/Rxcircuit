// SPDX-License-Identifier: MIT
//! The Tcl console (replaces tkcon): a terminal-style prompt on the window's own
//! interpreter, so every command acts on the open drawing (and is undoable).
//!
//! It looks like a terminal: a monospace scrollback with the prompt `% ` (`> ` while a
//! command continues on the next line: a command runs when it is complete, as
//! `info complete` says) and the input line at its bottom. The input line edits as
//! readline does (see [`op_for_key`] for the keys), with the history (Up/Down search
//! for entries starting with what was typed, Ctrl+R searches backwards for entries
//! containing it) kept between sessions in `console_history.txt` in the configuration
//! directory ([`config_dir`]), and Tab completion of commands, their option keywords
//! (from the function catalog), `$` variables and file names (after `source`,
//! `page load` ...). Results show in the normal text colour, `puts` output in blue,
//! engine messages in grey and errors in red; long output is cut to
//! [`MAX_RESULT_LINES`] lines.

use crate::core::Core;
use eframe::egui;

mod extras;
pub use extras::{find_line, matching, Find};
use std::path::{Path, PathBuf};

/// Most console lines kept.
const MAX_LINES: usize = 5000;
/// Most history entries kept (in memory and in the history file).
pub const MAX_HISTORY: usize = 1000;
/// Most lines shown of one result, error or block of printed output.
pub const MAX_RESULT_LINES: usize = 200;
/// Most characters shown of one line.
const MAX_LINE_CHARS: usize = 2000;
/// Largest history file read.
const MAX_HISTORY_BYTES: u64 = 4 << 20;
/// Most completion candidates listed.
const MAX_LISTED: usize = 120;
/// Most directory entries looked at for a file-name completion.
const MAX_DIR_ENTRIES: usize = 20000;
/// What the start-up header says about the console.
const HINT: &str = "Type Rxcircuit or Tcl commands here.";
/// The history file in the configuration directory.
pub const HISTORY_FILE: &str = "console_history.txt";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Input,
    Output,
    Result,
    Error,
    Message,
    /// This line of the start-up header.
    Logo(usize),
}

/// A reverse history search (Ctrl+R) in progress.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Search {
    pub query: String,
    /// The history entry found.
    pub hit: Option<usize>,
    /// Nothing (more) matches the query.
    pub failed: bool,
    /// The input line before the search (restored by Ctrl+G).
    saved: String,
}

#[derive(Clone, Debug, Default)]
pub struct Console {
    pub open: bool,
    pub lines: Vec<(LineKind, String)>,
    /// The command being typed (lines separated by `\n`).
    pub input: String,
    /// The cursor in `input` (a byte offset on a character boundary).
    pub cursor: usize,
    pub history: Vec<String>,
    /// The commands of this session, for `history save -commands`.
    typed: Vec<String>,
    /// Position while browsing the history (None: editing a new command).
    pub hist_pos: Option<usize>,
    /// What was typed before browsing (the prefix searched, restored after the last).
    hist_typed: String,
    pub search: Option<Search>,
    /// The last killed text (Ctrl+Y yanks it).
    kill: String,
    /// The history is saved here after each command (None: not saved).
    pub history_file: Option<PathBuf>,
    /// The console window has the keyboard: the main window's single-key shortcuts
    /// (the native menu's) are off.
    pub wants_keys: bool,
    /// Scroll to the input line on the next frame.
    scroll_end: bool,
    /// The previous key was Tab (a second Tab lists the candidates).
    tabbed: bool,
    /// Focus the input line on the next frame.
    focus: bool,
    /// Where the selection on the input line began; it ends at the cursor.
    anchor: Option<usize>,
    /// The mouse is selecting on the input line.
    selecting: bool,
    /// Where the menu's "Copy" was drawn in the last frame.
    copy_at: Option<egui::Rect>,
    /// The search of the scrollback, while open.
    pub find: Option<Find>,
}

/// One editing action of the input line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// Insert text at the cursor (typed or pasted).
    Insert(String),
    /// Insert a line break (Shift+Enter).
    Newline,
    /// Run the command if it is complete, otherwise continue it on a new line.
    Enter,
    Left,
    Right,
    WordLeft,
    WordRight,
    /// Start / end of the line.
    Home,
    End,
    Backspace,
    Delete,
    /// Delete the character under the cursor, or nothing on an empty line (Ctrl+D).
    DeleteChar,
    /// Kill to the end of the line (Ctrl+K).
    KillEnd,
    /// Kill to the start of the line (Ctrl+U).
    KillStart,
    /// Kill the whitespace-separated word before the cursor (Ctrl+W).
    KillWord,
    /// Kill the word before the cursor (Alt+Backspace).
    KillWordBack,
    /// Kill the word after the cursor (Alt+D).
    KillWordForward,
    /// Insert the last killed text (Ctrl+Y).
    Yank,
    /// History: previous / next (or the line above / below in a multi-line command).
    Up,
    Down,
    Tab,
    /// Drop the input line (Ctrl+C on macOS).
    Cancel,
    /// The movement given, selecting what it passes over (with Shift).
    Select(Box<Op>),
    /// Clear the scrollback (Ctrl+L).
    Clear,
    /// Reverse history search (Ctrl+R).
    SearchBack,
    /// Leave the search, restoring the line (Ctrl+G).
    Abort,
    /// Leave the search keeping the line found (Escape).
    Escape,
}

fn prev_boundary(s: &str, i: usize) -> usize {
    s.get(..i)
        .and_then(|p| p.char_indices().next_back())
        .map_or(0, |(j, _)| j)
}

fn next_boundary(s: &str, i: usize) -> usize {
    s.get(i..)
        .and_then(|r| r.chars().next())
        .map_or(s.len(), |c| i + c.len_utf8())
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Start of the readline word before `i` (letters, digits, `_`).
fn word_start(s: &str, i: usize) -> usize {
    let mut j = i;
    let before = |j: usize| s.get(..j).and_then(|p| p.chars().next_back());
    while let Some(c) = before(j) {
        if is_word(c) {
            break;
        }
        j -= c.len_utf8();
    }
    while let Some(c) = before(j) {
        if !is_word(c) {
            break;
        }
        j -= c.len_utf8();
    }
    j
}

/// End of the readline word after `i`.
fn word_end(s: &str, i: usize) -> usize {
    let mut j = i;
    let after = |j: usize| s.get(j..).and_then(|r| r.chars().next());
    while let Some(c) = after(j) {
        if is_word(c) {
            break;
        }
        j += c.len_utf8();
    }
    while let Some(c) = after(j) {
        if !is_word(c) {
            break;
        }
        j += c.len_utf8();
    }
    j
}

impl Console {
    fn push_raw(&mut self, k: LineKind, l: &str) {
        let l = match l.char_indices().nth(MAX_LINE_CHARS) {
            Some((i, _)) => format!("{}…", l.get(..i).unwrap_or("")),
            None => l.to_string(),
        };
        self.lines.push((k, l));
    }

    /// Add text (one or more lines); more than [`MAX_RESULT_LINES`] lines are cut.
    pub(crate) fn push(&mut self, k: LineKind, s: &str) {
        let body = s.strip_suffix('\n').unwrap_or(s);
        let n = body.split('\n').count();
        for l in body.split('\n').take(MAX_RESULT_LINES) {
            self.push_raw(k, l);
        }
        if n > MAX_RESULT_LINES {
            let more = n - MAX_RESULT_LINES;
            self.push_raw(LineKind::Message, &format!("… ({more} more lines)"));
        }
        if self.lines.len() > MAX_LINES {
            let cut = self.lines.len() - MAX_LINES;
            self.lines.drain(..cut);
        }
        self.scroll_end = true;
    }

    /// The start-up header.
    pub fn logo(&mut self) {
        for (i, line) in crate::logo::lines(HINT).into_iter().enumerate() {
            let text: String = line.into_iter().map(|(_, t)| t).collect();
            self.push(LineKind::Logo(i), &text);
        }
        self.message("");
    }

    /// `history`: the commands typed, numbered.
    pub fn list_history(&mut self) {
        let all: Vec<String> = self
            .history
            .iter()
            .enumerate()
            .map(|(i, h)| format!("{:>6}  {h}", i + 1))
            .collect();
        self.push(LineKind::Result, &all.join("\n"));
    }

    /// `history save`: write the scrollback, or only this session's commands, to a file.
    pub fn save_history(&mut self, path: &Path, commands: bool, force: bool) {
        let text = if commands {
            self.typed.iter().map(|c| format!("{c}\n")).collect()
        } else {
            scrollback_text(self)
        };
        match write_new(path, &text, force) {
            Ok(()) => self.message(&format!("Saved {}", path.display())),
            Err(e) => self.push(LineKind::Error, &e),
        }
    }

    /// Printed output (`puts`).
    pub fn output(&mut self, s: &str) {
        self.push(LineKind::Output, s);
    }

    /// An engine message.
    pub fn message(&mut self, s: &str) {
        self.push(LineKind::Message, s);
    }

    /// Open the console window with the keyboard on its input line.
    pub fn raise(&mut self) {
        self.open = true;
        self.focus = true;
        self.scroll_end = true;
    }

    /// Keep the cursor inside the input, on a character boundary.
    fn clamp(&mut self) {
        let mut c = self.cursor.min(self.input.len());
        while c > 0 && !self.input.is_char_boundary(c) {
            c -= 1;
        }
        self.cursor = c;
    }

    /// Replace the input line, cursor at its end.
    pub fn set_input(&mut self, s: &str) {
        self.input = s.to_string();
        self.cursor = self.input.len();
        self.anchor = None;
    }

    /// The input changed by typing: a new history search starts from it.
    fn edited(&mut self) {
        self.hist_pos = None;
        self.scroll_end = true;
    }

    fn line_start(&self) -> usize {
        self.input
            .get(..self.cursor)
            .and_then(|p| p.rfind('\n'))
            .map_or(0, |i| i + 1)
    }

    fn line_end(&self) -> usize {
        self.input
            .get(self.cursor..)
            .and_then(|r| r.find('\n'))
            .map_or(self.input.len(), |i| self.cursor + i)
    }

    fn kill_range(&mut self, a: usize, b: usize) {
        let (a, b) = (a.min(b), a.max(b));
        if a == b {
            return;
        }
        if let Some(t) = self.input.get(a..b) {
            self.kill = t.to_string();
            self.input.replace_range(a..b, "");
            self.cursor = a;
            self.edited();
        }
    }

    /// The selected part of the input line, as byte offsets.
    fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor?.min(self.input.len());
        let (a, b) = (a.min(self.cursor), a.max(self.cursor));
        (a < b && self.input.get(a..b).is_some()).then_some((a, b))
    }

    pub fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selection()?;
        self.input.get(a..b).map(str::to_string)
    }

    /// Remove the selected text. Returns whether there was any.
    fn delete_selection(&mut self) -> bool {
        let Some((a, b)) = self.selection() else {
            self.anchor = None;
            return false;
        };
        self.input.replace_range(a..b, "");
        self.cursor = a;
        self.anchor = None;
        self.edited();
        true
    }

    /// Remove the selected text and return it.
    pub fn cut(&mut self) -> Option<String> {
        let t = self.selected_text();
        self.delete_selection();
        t
    }

    pub fn open_find(&mut self) {
        let find = self.find.get_or_insert_with(Find::default);
        find.focus = true;
    }

    /// Insert text at the cursor (`\r\n` and `\r` become line breaks).
    pub fn insert(&mut self, t: &str) {
        self.clamp();
        let t = t.replace("\r\n", "\n").replace('\r', "\n");
        let t: String = t
            .chars()
            .filter(|c| *c == '\n' || !c.is_control() || *c == '\t')
            .collect();
        self.delete_selection();
        self.input.insert_str(self.cursor, &t);
        self.cursor += t.len();
        self.edited();
    }

    /// The editing actions that need nothing but the input line. Returns false for the
    /// others (Enter, Tab, Cancel, Clear, the history and the search).
    pub fn edit(&mut self, op: &Op) -> bool {
        self.clamp();
        if let Op::Select(movement) = op {
            let from = self.anchor.unwrap_or(self.cursor);
            self.edit(movement);
            self.anchor = Some(from);
            return true;
        }
        if matches!(op, Op::Backspace | Op::Delete | Op::DeleteChar) && self.delete_selection() {
            return true;
        }
        if !matches!(op, Op::Insert(_) | Op::Newline | Op::Yank) {
            self.anchor = None;
        }
        let s = &self.input;
        let c = self.cursor;
        match op {
            Op::Insert(t) => self.insert(t),
            Op::Newline => self.insert("\n"),
            Op::Left => self.cursor = prev_boundary(s, c),
            Op::Right => self.cursor = next_boundary(s, c),
            Op::WordLeft => self.cursor = word_start(s, c),
            Op::WordRight => self.cursor = word_end(s, c),
            Op::Home => self.cursor = self.line_start(),
            Op::End => self.cursor = self.line_end(),
            Op::Backspace => {
                if c > 0 {
                    let p = prev_boundary(s, c);
                    self.input.replace_range(p..c, "");
                    self.cursor = p;
                    self.edited();
                }
            }
            Op::Delete | Op::DeleteChar => {
                if c < s.len() {
                    let n = next_boundary(s, c);
                    self.input.replace_range(c..n, "");
                    self.edited();
                }
            }
            Op::KillEnd => {
                let e = self.line_end();
                // at the end of a line: join the next one (as Emacs does)
                let e = if e == c { next_boundary(s, c) } else { e };
                self.kill_range(c, e);
            }
            Op::KillStart => {
                let b = self.line_start();
                self.kill_range(b, c);
            }
            Op::KillWord => {
                let mut j = c;
                let before = |j: usize| s.get(..j).and_then(|p| p.chars().next_back());
                while let Some(ch) = before(j).filter(|ch| ch.is_whitespace()) {
                    j -= ch.len_utf8();
                }
                while let Some(ch) = before(j).filter(|ch| !ch.is_whitespace()) {
                    j -= ch.len_utf8();
                }
                self.kill_range(j, c);
            }
            Op::KillWordBack => {
                let j = word_start(s, c);
                self.kill_range(j, c);
            }
            Op::KillWordForward => {
                let j = word_end(s, c);
                self.kill_range(c, j);
            }
            Op::Yank => {
                let k = self.kill.clone();
                self.insert(&k);
            }
            _ => return false,
        }
        true
    }

    /// Previous (`up`) or next history entry starting with what was typed before
    /// browsing; after the newest entry, what was typed comes back.
    pub fn browse(&mut self, up: bool) {
        if self.hist_pos.is_none() {
            if !up {
                return;
            }
            self.hist_typed = self.input.clone();
        }
        let prefix = self.hist_typed.clone();
        let n = self.history.len();
        let shown = self.input.clone();
        let fits = |h: &String| h.starts_with(&prefix) && *h != shown;
        if up {
            let from = self.hist_pos.unwrap_or(n).min(n);
            if let Some(i) = (0..from)
                .rev()
                .find(|&i| self.history.get(i).is_some_and(fits))
            {
                self.hist_pos = Some(i);
                let h = self.history.get(i).cloned().unwrap_or_default();
                self.set_input(&h);
            }
        } else {
            let from = self.hist_pos.map_or(n, |p| p + 1);
            match (from..n).find(|&i| self.history.get(i).is_some_and(fits)) {
                Some(i) => {
                    self.hist_pos = Some(i);
                    let h = self.history.get(i).cloned().unwrap_or_default();
                    self.set_input(&h);
                }
                None => {
                    self.hist_pos = None;
                    let t = self.hist_typed.clone();
                    self.set_input(&t);
                }
            }
        }
        self.scroll_end = true;
    }

    /// Up or Down: a line up or down in a multi-line command, else the history.
    fn vertical(&mut self, up: bool) {
        self.clamp();
        let start = self.line_start();
        let col = self
            .input
            .get(start..self.cursor)
            .map_or(0, |t| t.chars().count());
        let target = if up {
            (start > 0).then(|| {
                let prev_end = start - 1;
                let prev_start = self
                    .input
                    .get(..prev_end)
                    .and_then(|p| p.rfind('\n'))
                    .map_or(0, |i| i + 1);
                (prev_start, prev_end)
            })
        } else {
            let end = self.line_end();
            (end < self.input.len()).then(|| {
                let next_start = end + 1;
                let next_end = self
                    .input
                    .get(next_start..)
                    .and_then(|r| r.find('\n'))
                    .map_or(self.input.len(), |i| next_start + i);
                (next_start, next_end)
            })
        };
        match target {
            // browsing the history moves through entries, not their lines
            Some((a, b)) if self.hist_pos.is_none() => {
                let line = self.input.get(a..b).unwrap_or("");
                let off = line.char_indices().nth(col).map_or(line.len(), |(i, _)| i);
                self.cursor = a + off;
            }
            _ => self.browse(up),
        }
    }

    /// Find the newest history entry before `from` containing the query.
    fn search_from(&mut self, from: usize) {
        let Some(s) = self.search.as_mut() else {
            return;
        };
        let q = s.query.clone();
        let from = from.min(self.history.len());
        match (0..from)
            .rev()
            .find(|&i| self.history.get(i).is_some_and(|h| h.contains(&q)))
        {
            Some(i) => {
                s.hit = Some(i);
                s.failed = false;
            }
            None => s.failed = true,
        }
    }

    /// The text the search shows (the entry found, or the line before the search).
    pub fn search_text(&self) -> String {
        match &self.search {
            Some(s) => match s.hit {
                Some(i) => self.history.get(i).cloned().unwrap_or_default(),
                None => s.saved.clone(),
            },
            None => self.input.clone(),
        }
    }

    /// Leave the search with the entry found on the input line.
    fn accept_search(&mut self) {
        if self.search.is_some() {
            let t = self.search_text();
            self.search = None;
            self.set_input(&t);
            self.hist_pos = None;
        }
    }

    /// An action during a reverse search. Returns the action to carry out after the
    /// search ended, if any.
    fn search_op(&mut self, op: Op) -> Option<Op> {
        let n = self.history.len();
        match op {
            Op::Insert(t) => {
                if let Some(s) = self.search.as_mut() {
                    s.query.push_str(&t);
                    let from = s.hit.map_or(n, |h| h + 1);
                    self.search_from(from);
                }
                None
            }
            Op::Backspace => {
                if let Some(s) = self.search.as_mut() {
                    s.query.pop();
                    s.hit = None;
                    s.failed = false;
                }
                if self.search.as_ref().is_some_and(|s| !s.query.is_empty()) {
                    self.search_from(n);
                }
                None
            }
            Op::SearchBack => {
                let from = self.search.as_ref().and_then(|s| s.hit).unwrap_or(n);
                self.search_from(from);
                None
            }
            Op::Abort => {
                if let Some(s) = self.search.take() {
                    self.set_input(&s.saved);
                }
                None
            }
            Op::Escape => {
                self.accept_search();
                None
            }
            other => {
                self.accept_search();
                Some(other)
            }
        }
    }

    /// Load the history from `path` and save it there after each command from now on.
    pub fn attach_history(&mut self, path: Option<PathBuf>) {
        if let Some(p) = &path {
            let mut h = load_history(p);
            // commands typed before (e.g. `rxcircuit gui --eval`) come after the saved ones
            h.append(&mut self.history);
            let cut = h.len().saturating_sub(MAX_HISTORY);
            h.drain(..cut);
            self.history = h;
        }
        self.history_file = path;
    }

    fn remember(&mut self, cmd: &str) {
        if cmd.split_whitespace().next() != Some("history") {
            self.typed.push(cmd.to_string());
            let cut = self.typed.len().saturating_sub(MAX_HISTORY);
            self.typed.drain(..cut);
        }
        if self.history.last().map(String::as_str) != Some(cmd) {
            self.history.push(cmd.to_string());
            let cut = self.history.len().saturating_sub(MAX_HISTORY);
            self.history.drain(..cut);
        }
        if let Some(p) = &self.history_file {
            if let Err(e) = save_history(p, &self.history) {
                let m = format!("cannot save the console history {}: {e}", p.display());
                self.history_file = None;
                self.message(&m);
            }
        }
    }
}

/// Write `text` to `path`; a file that exists is replaced only with `force`.
fn write_new(path: &std::path::Path, text: &str, force: bool) -> Result<(), String> {
    let cannot = |e: std::io::Error| format!("cannot write {}: {e}", path.display());
    if force {
        return std::fs::write(path, text).map_err(cannot);
    }
    let mut f = match std::fs::File::create_new(path) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(format!(
                "{} exists; add -force to replace it",
                path.display()
            ))
        }
        r => r.map_err(cannot)?,
    };
    std::io::Write::write_all(&mut f, text.as_bytes()).map_err(cannot)
}

/// The configuration directory of Rxcircuit (the key-binding file's, see
/// [`crate::keyfile::config_dir`]).
pub fn config_dir() -> Option<PathBuf> {
    crate::keyfile::config_dir()
}

/// Where the console history is kept.
pub fn default_history_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join(HISTORY_FILE))
}

/// One history entry as a line of the history file (`\` and line breaks escaped).
fn encode_entry(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            c => o.push(c),
        }
    }
    o
}

fn decode_entry(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            o.push(c);
            continue;
        }
        match it.next() {
            Some('n') => o.push('\n'),
            Some('r') => o.push('\r'),
            Some(c) => o.push(c),
            None => o.push('\\'),
        }
    }
    o
}

/// The history saved in `path` (oldest first; empty if there is none).
pub fn load_history(path: &Path) -> Vec<String> {
    let too_big = std::fs::metadata(path).map_or(true, |m| m.len() > MAX_HISTORY_BYTES);
    if too_big {
        return Vec::new();
    }
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut h: Vec<String> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(decode_entry)
        .collect();
    let cut = h.len().saturating_sub(MAX_HISTORY);
    h.drain(..cut);
    h
}

/// Save the history to `path` (the newest [`MAX_HISTORY`] entries), atomically: a
/// temporary file in the same directory renamed over the old one.
pub fn save_history(path: &Path, history: &[String]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let skip = history.len().saturating_sub(MAX_HISTORY);
    let mut text = String::new();
    for h in history.iter().skip(skip) {
        text.push_str(&encode_entry(h));
        text.push('\n');
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| HISTORY_FILE.to_string());
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let r = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Whether `script` is a complete Tcl command (`info complete`).
pub fn complete(core: &mut Core, script: &str) -> bool {
    core.script
        .interp
        .call(&[
            "info".to_string(),
            "complete".to_string(),
            rxc_model::path::typed(script),
        ])
        .map(|r| r.trim() == "1")
        .unwrap_or(true)
}

/// How many Tcl commands one console command may run before it is stopped.
const STEP_LIMIT: u64 = 20_000_000;

/// Evaluate the console's input: echo it, run it, show the result or error.
pub fn submit(core: &mut Core) {
    let text = std::mem::take(&mut core.console.input);
    core.console.cursor = 0;
    core.console.hist_pos = None;
    core.console.search = None;
    core.console.anchor = None;
    let mut cmd = text.trim_end().to_string();
    if cmd.trim().is_empty() {
        core.console.push(LineKind::Input, "%");
        return;
    }
    if cmd.trim() == "!!" {
        match core.console.history.last() {
            Some(h) => cmd = h.clone(),
            None => {
                core.console.push(LineKind::Input, "% !!");
                core.console
                    .push(LineKind::Error, "!!: no previous command");
                return;
            }
        }
    }
    for (i, l) in cmd.split('\n').enumerate() {
        let p = if i == 0 { "% " } else { "> " };
        core.console.push(LineKind::Input, &format!("{p}{l}"));
    }
    // words of the console itself, as in tkcon
    match cmd.trim() {
        "clear" => {
            core.console.lines.clear();
            return;
        }
        // (with arguments, or in a script, it is the Tcl command: core.rs)
        "history" => {
            core.console.list_history();
            return;
        }
        _ => {}
    }
    core.console.remember(&cmd);
    // the window cannot be interrupted while a command runs: stop a runaway loop
    core.script.interp.set_step_limit(Some(STEP_LIMIT));
    let result = core.eval(&rxc_model::path::typed(&cmd));
    core.script.interp.set_step_limit(None);
    match result {
        Ok(r) if !r.is_empty() => core.console.push(LineKind::Result, &r),
        Ok(_) => {}
        Err(e) => core.console.push(LineKind::Error, &e),
    }
}

/// Carry out one editing action on the console's input line.
pub fn apply(core: &mut Core, op: Op) {
    let tab = op == Op::Tab;
    let op = if core.console.search.is_some() {
        match core.console.search_op(op) {
            Some(o) => o,
            None => return,
        }
    } else {
        op
    };
    if core.console.edit(&op) {
        core.console.tabbed = false;
        return;
    }
    match op {
        Op::Enter => {
            let t = core.console.input.clone();
            if complete(core, &t) {
                submit(core);
            } else {
                // a command continues on the next line
                core.console.cursor = core.console.input.len();
                core.console.insert("\n");
            }
        }
        Op::Up => core.console.vertical(true),
        Op::Down => core.console.vertical(false),
        Op::Tab => tab_complete(core),
        Op::Cancel => {
            let c = &mut core.console;
            let shown: Vec<String> = c.input.split('\n').map(str::to_string).collect();
            for (i, l) in shown.iter().enumerate() {
                let p = if i == 0 { "% " } else { "> " };
                let end = if i + 1 == shown.len() { "^C" } else { "" };
                c.push(LineKind::Input, &format!("{p}{l}{end}"));
            }
            c.input.clear();
            c.cursor = 0;
            c.hist_pos = None;
        }
        Op::Clear => {
            core.console.lines.clear();
        }
        // drop the selection, else the line (Ctrl+Y brings it back)
        Op::Escape => {
            let c = &mut core.console;
            if c.anchor.take().is_none() && !c.input.is_empty() {
                c.kill = std::mem::take(&mut c.input);
                c.cursor = 0;
                c.hist_pos = None;
            }
        }
        Op::SearchBack => {
            let c = &mut core.console;
            c.search = Some(Search {
                saved: c.input.clone(),
                ..Search::default()
            });
        }
        _ => {}
    }
    core.console.tabbed = tab;
}

/// Tab: complete the word at the cursor (the common start of all candidates); a second
/// Tab lists the candidates.
fn tab_complete(core: &mut Core) {
    core.console.clamp();
    let cursor = core.console.cursor;
    let input = core.console.input.clone();
    let (start, cands) = completions(core, &input, cursor);
    let c = &mut core.console;
    let Some(word) = input.get(start..cursor) else {
        return;
    };
    if cands.is_empty() {
        return;
    }
    let common = common_prefix(&cands);
    if cands.len() == 1 {
        let cand = common.clone();
        // a file name inside braces or quotes, or a directory, goes on
        let open = input.get(..start).and_then(|p| p.chars().next_back());
        let space = !cand.ends_with('/') && !matches!(open, Some('{') | Some('"'));
        let next = input.get(cursor..).and_then(|r| r.chars().next());
        let add = if space && next.is_none_or(|ch| !ch.is_whitespace()) {
            " "
        } else {
            ""
        };
        c.input
            .replace_range(start..cursor, &format!("{cand}{add}"));
        c.cursor = start + cand.len() + add.len();
        c.edited();
    } else if common.len() > word.len() {
        c.input.replace_range(start..cursor, &common);
        c.cursor = start + common.len();
        c.edited();
    } else if c.tabbed {
        list_candidates(c, &cands);
    }
}

/// Show completion candidates in columns.
fn list_candidates(c: &mut Console, cands: &[String]) {
    let shown: Vec<&String> = cands.iter().take(MAX_LISTED).collect();
    let width = shown.iter().map(|s| s.chars().count()).max().unwrap_or(1) + 2;
    let per_row = (78 / width).max(1);
    // the line being typed, as a terminal shows it above the list
    let first = c.input.split('\n').next_back().unwrap_or("").to_string();
    let p = if c.input.contains('\n') { "> " } else { "% " };
    c.push(LineKind::Input, &format!("{p}{first}"));
    for row in shown.chunks(per_row) {
        let mut l = String::new();
        for s in row {
            l.push_str(&format!("{s:<width$}"));
        }
        c.push(LineKind::Message, l.trim_end());
    }
    if cands.len() > MAX_LISTED {
        let more = cands.len() - MAX_LISTED;
        c.push(LineKind::Message, &format!("… ({more} more)"));
    }
}

fn common_prefix(c: &[String]) -> String {
    let Some(first) = c.first() else {
        return String::new();
    };
    let mut n = first.len();
    for s in c.iter().skip(1) {
        let m = first
            .char_indices()
            .zip(s.chars())
            .find(|((_, a), b)| a != b)
            .map_or(first.len().min(s.len()), |((i, _), _)| i);
        n = n.min(m);
    }
    first.get(..n).unwrap_or("").to_string()
}

/// The words of a Tcl list result.
fn tcl_words(core: &mut Core, script: &str) -> Vec<String> {
    let r = core.script.interp.eval(script).unwrap_or_default();
    rxc_tcl::parse_list(&r).unwrap_or_default()
}

/// Commands whose arguments are file names (the word after them).
const FILE_COMMANDS: [&[&str]; 8] = [
    &["history", "save"],
    &["source"],
    &["page", "load"],
    &["page", "import"],
    &["library", "load"],
    &["library", "import"],
    &["cd"],
    &["open"],
];

/// Subcommands of Tcl's ensemble commands.
const TCL_SUBCOMMANDS: [(&str, &str); 7] = [
    ("history", "save"),
    ("info", "args body cmdcount commands complete default exists frame globals hostname level library locals nameofexecutable patchlevel procs script sharedlibextension tclversion vars"),
    ("string", "compare equal first index is last length map match range repeat replace reverse tolower totitle toupper trim trimleft trimright wordend wordstart"),
    ("file", "atime attributes copy delete dirname executable exists extension isdirectory isfile join lstat mkdir mtime nativename normalize owned pathtype readable rename rootname separator size split stat tail tempfile type volumes writable"),
    ("array", "anymore donesearch exists get names nextelement set size startsearch statistics unset"),
    ("dict", "append create exists filter for get incr info keys lappend map merge remove replace set size unset update values with"),
    ("namespace", "children code current delete ensemble eval exists export forget import inscope origin parent path qualifiers tail unknown upvar which"),
];

/// Completion candidates for the word that ends at `cursor` in `line`: where the word
/// starts, and the words it may become (sorted, without repeats).
pub fn completions(core: &mut Core, line: &str, cursor: usize) -> (usize, Vec<String>) {
    let cursor = cursor.min(line.len());
    let before = line.get(..cursor).unwrap_or("");
    let start = before
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace() || "[]{}\";".contains(*c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let word = before.get(start..).unwrap_or("");
    let mut out: Vec<String> = Vec::new();
    // a variable
    if let Some(d) = word.rfind('$') {
        let head = word.get(..=d).unwrap_or("$");
        let name = word.get(d + 1..).unwrap_or("");
        let mut vars = tcl_words(core, "info vars");
        vars.extend(tcl_words(core, "info globals"));
        out = vars
            .into_iter()
            .filter(|v| v.starts_with(name))
            .map(|v| format!("{head}{v}"))
            .collect();
        out.sort();
        out.dedup();
        return (start, out);
    }
    // the words of the command before this one
    let cmd_start = before
        .get(..start)
        .unwrap_or("")
        .rfind(['[', ';', '\n'])
        .map_or(0, |i| i + 1);
    let prev: Vec<&str> = before
        .get(cmd_start..start)
        .unwrap_or("")
        .split_whitespace()
        .collect();
    if prev.is_empty() {
        let mut names = tcl_words(core, "info commands");
        names.extend(tcl_words(core, "info procs"));
        if word.contains("::") {
            names.extend(tcl_words(core, "info commands ::xcircuit::*"));
        }
        if let Ok(cat) = rxc_mcp::catalog::Catalog::embedded() {
            names.extend(cat.kind("commands").iter().map(|e| e.name.clone()));
        }
        let lead = word.starts_with("::");
        let w = word.trim_start_matches("::");
        out = names
            .into_iter()
            .map(|n| n.trim_start_matches("::").to_string())
            .filter(|n| n.starts_with(w))
            .map(|n| if lead { format!("::{n}") } else { n })
            .collect();
    } else {
        let first = prev.first().copied().unwrap_or("").trim_start_matches("::");
        let base = first.strip_prefix("xcircuit::").unwrap_or(first);
        let mut args: Vec<&str> = vec![base];
        args.extend(prev.iter().skip(1).copied());
        if FILE_COMMANDS.contains(&args.as_slice()) {
            return (start, file_candidates(word));
        }
        if prev.len() == 1 {
            if let Some((_, subs)) = TCL_SUBCOMMANDS.iter().find(|(c, _)| *c == base) {
                out.extend(subs.split(' ').map(str::to_string));
            }
        }
        if let Ok(cat) = rxc_mcp::catalog::Catalog::embedded() {
            let full = format!("xcircuit::{base}");
            if let Some(e) = cat
                .kind("commands")
                .into_iter()
                .find(|e| e.name == full || e.name == first)
            {
                out.extend(e.list("options").into_iter().map(str::to_string));
            }
        }
        out.retain(|o| o.starts_with(word) && !o.is_empty() && !o.contains(char::is_whitespace));
    }
    out.sort();
    out.dedup();
    (start, out)
}

/// File names that complete `word` (directories end with `/`).
pub fn file_candidates(word: &str) -> Vec<String> {
    let sep = |c: char| c == '/' || (cfg!(windows) && c == '\\');
    let (dir, name) = match word.rfind(sep) {
        Some(i) => (
            word.get(..=i).unwrap_or(""),
            word.get(i + 1..).unwrap_or(""),
        ),
        None => ("", word),
    };
    let path: PathBuf = if dir.is_empty() {
        PathBuf::from(".")
    } else if let Some(rest) = dir.strip_prefix("~/") {
        match std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            Some(h) => PathBuf::from(h).join(rest),
            None => PathBuf::from(dir),
        }
    } else {
        PathBuf::from(dir)
    };
    let Ok(rd) = std::fs::read_dir(&path) else {
        return Vec::new();
    };
    let mut out: Vec<String> = rd
        .take(MAX_DIR_ENTRIES)
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            if !n.starts_with(name) || (n.starts_with('.') && !name.starts_with('.')) {
                return None;
            }
            let is_dir = e.path().is_dir();
            Some(format!("{dir}{n}{}", if is_dir { "/" } else { "" }))
        })
        .collect();
    out.sort();
    out
}

/// The editing action of a key press in the console (None: not an editing key).
///
/// | Keys | Action |
/// |---|---|
/// | Enter | run (a complete command) or continue on a new line |
/// | Shift+Enter | new line |
/// | Left/Right, Ctrl+B/F | character left / right |
/// | Alt+Left/Right, Alt+B/F (Ctrl+Left/Right off macOS) | word left / right |
/// | Home/End, Ctrl+A/E (Cmd+Left/Right on macOS) | start / end of line |
/// | Backspace, Ctrl+H; Delete, Ctrl+D | delete before / at the cursor |
/// | Ctrl+K, Ctrl+U, Ctrl+W, Alt+Backspace, Alt+D | kill to end / to start / word back / word back / word forward |
/// | Ctrl+Y | yank the last killed text |
/// | Up/Down, Ctrl+P/N | history (entries starting with what was typed) |
/// | Ctrl+R | reverse history search (Ctrl+R again: older; Ctrl+G: cancel; Esc: keep) |
/// | Tab | complete (twice: list) |
/// | Ctrl+X, Ctrl+C, Ctrl+V | cut, copy, paste (Cmd on macOS; Ctrl+C there cancels the line) |
/// | Shift+arrows, Shift+Home/End, mouse drag | select on the input line |
/// | Escape | drop the selection, else clear the line |
/// | Ctrl+Shift+F | find in the output |
/// | Ctrl+L | clear the scrollback |
pub fn op_for_key(key: egui::Key, m: egui::Modifiers) -> Option<Op> {
    use egui::Key as K;
    let mac = cfg!(target_os = "macos");
    let word_mod = m.alt || (!mac && m.ctrl);
    // Shift with a movement selects
    if m.shift && matches!(key, K::ArrowLeft | K::ArrowRight | K::Home | K::End) {
        let plain = egui::Modifiers { shift: false, ..m };
        return op_for_key(key, plain).map(|o| Op::Select(Box::new(o)));
    }
    Some(match key {
        K::Enter if m.shift => Op::Newline,
        K::Enter => Op::Enter,
        K::Tab => Op::Tab,
        K::Escape => Op::Escape,
        K::Backspace if mac && m.mac_cmd => Op::KillStart,
        K::Backspace if m.alt || m.ctrl => Op::KillWordBack,
        K::Backspace => Op::Backspace,
        K::Delete => Op::Delete,
        K::ArrowLeft if mac && m.mac_cmd => Op::Home,
        K::ArrowRight if mac && m.mac_cmd => Op::End,
        K::ArrowLeft if word_mod => Op::WordLeft,
        K::ArrowRight if word_mod => Op::WordRight,
        K::ArrowLeft => Op::Left,
        K::ArrowRight => Op::Right,
        K::ArrowUp => Op::Up,
        K::ArrowDown => Op::Down,
        K::Home => Op::Home,
        K::End => Op::End,
        k if m.ctrl && !m.alt && !m.shift => match k {
            K::A => Op::Home,
            K::E => Op::End,
            K::B => Op::Left,
            K::F => Op::Right,
            K::H => Op::Backspace,
            K::D => Op::DeleteChar,
            K::K => Op::KillEnd,
            K::U => Op::KillStart,
            K::W => Op::KillWord,
            K::Y => Op::Yank,
            K::P => Op::Up,
            K::N => Op::Down,
            K::C => Op::Cancel,
            K::L => Op::Clear,
            K::R => Op::SearchBack,
            K::G => Op::Abort,
            _ => return None,
        },
        k if m.alt && !m.ctrl && !m.command => match k {
            K::B => Op::WordLeft,
            K::F => Op::WordRight,
            K::D => Op::KillWordForward,
            _ => return None,
        },
        _ => return None,
    })
}

fn colour(ui: &egui::Ui, k: LineKind) -> egui::Color32 {
    let dark = ui.visuals().dark_mode;
    match k {
        LineKind::Input => ui.visuals().strong_text_color(),
        LineKind::Result | LineKind::Logo(_) => ui.visuals().text_color(),
        LineKind::Error if dark => egui::Color32::from_rgb(255, 105, 97),
        LineKind::Error => egui::Color32::from_rgb(190, 20, 20),
        LineKind::Output if dark => egui::Color32::from_rgb(120, 170, 230),
        LineKind::Output => egui::Color32::from_rgb(30, 80, 160),
        LineKind::Message => ui.visuals().weak_text_color(),
    }
}

/// Line `i` of the start-up header in its colours.
fn logo_line(ui: &egui::Ui, i: usize, font: &egui::FontId) -> egui::text::LayoutJob {
    use crate::logo::Ink;
    let dark = ui.visuals().dark_mode;
    let mut job = egui::text::LayoutJob::default();
    for (ink, text) in crate::logo::lines(HINT)
        .into_iter()
        .nth(i)
        .unwrap_or_default()
    {
        let c = match ink {
            Ink::Text => ui.visuals().text_color(),
            Ink::Input => colour(ui, LineKind::Error),
            Ink::Capacitor => colour(ui, LineKind::Output),
            Ink::Ground if dark => egui::Color32::from_rgb(110, 200, 130),
            Ink::Ground => egui::Color32::from_rgb(20, 130, 50),
        };
        job.append(&text, 0.0, egui::TextFormat::simple(font.clone(), c));
    }
    job
}

/// The rows of the input area: (prompt + text, byte offset of the text's start in the
/// input), and the row and column (bytes) of the cursor.
fn input_rows(c: &Console) -> (Vec<(String, usize)>, usize, usize) {
    if let Some(s) = &c.search {
        let what = if s.failed {
            "failed reverse-i-search"
        } else {
            "reverse-i-search"
        };
        let text = c.search_text();
        let first = text.split('\n').next().unwrap_or("");
        let head = format!("({what})`{}': ", s.query);
        let col = head.len() - 3;
        return (vec![(format!("{head}{first}"), 0)], 0, col);
    }
    let mut rows = Vec::new();
    let mut off = 0;
    let (mut crow, mut ccol) = (0, 0);
    for (i, l) in c.input.split('\n').enumerate() {
        let p = if i == 0 { "% " } else { "> " };
        if c.cursor >= off && c.cursor <= off + l.len() {
            crow = i;
            ccol = p.len() + (c.cursor - off);
        }
        rows.push((format!("{p}{l}"), off));
        off += l.len() + 1;
    }
    (rows, crow, ccol)
}

/// The whole scrollback as text (for Copy All).
pub fn scrollback_text(c: &Console) -> String {
    let mut t = String::new();
    for (_, l) in &c.lines {
        t.push_str(l);
        t.push('\n');
    }
    t
}

/// Draw the console window.
pub fn show(ctx: &egui::Context, core: &mut Core) {
    if !core.console.open {
        if core.console.wants_keys {
            core.console.wants_keys = false;
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        return;
    }
    let mut open = true;
    let mut keys = false;
    crate::window::host(
        ctx,
        "rxc-console",
        "Tcl Console (drawing)",
        [640.0, 380.0],
        &mut open,
        |ui| keys = body(ui, core),
    );
    if !open {
        core.console.open = false;
        keys = false;
    }
    if keys != core.console.wants_keys {
        core.console.wants_keys = keys;
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

/// The console's contents. Returns whether it has the keyboard.
pub(crate) fn body(ui: &mut egui::Ui, core: &mut Core) -> bool {
    let id = egui::Id::unique("rxc-console-input");
    let ctx = ui.ctx().clone();
    let native = !ctx.embed_viewports();
    let window_focused = ui.input(|i| i.focused);
    // in its own window the console always has the keyboard; inside the main window
    // only once clicked
    let finding =
        core.console.find.is_some() && ui.memory(|m| m.focused().is_some_and(|f| f != id));
    if core.console.focus
        || (native && window_focused && !finding && !ui.memory(|m| m.has_focus(id)))
    {
        core.console.focus = false;
        ui.memory_mut(|m| m.request_focus(id));
    }
    let focused = ui.memory(|m| m.has_focus(id));
    if focused {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            )
        });
        handle_keys(ui, core);
    }
    let font = egui::FontId::monospace(13.0);
    let row_h = ui.fonts_mut(|f| f.row_height(&font));
    extras::find_bar(ui, core);
    // egui drops the selection of the output as soon as anything else is pressed, the
    // menu's "Copy" included: ask for the copy while that press still sees it
    if let Some(r) = core.console.copy_at.take() {
        ui.input_mut(|i| {
            if i.pointer.primary_pressed()
                && i.pointer.interact_pos().is_some_and(|p| r.contains(p))
            {
                i.events.push(egui::Event::Copy);
            }
        });
    }
    let (rows, crow, ccol) = input_rows(&core.console);
    let selection = core.console.selection();
    let pair = matching(&core.console.input, core.console.cursor);
    let nlines = core.console.lines.len();
    let total = nlines + rows.len();
    let frame = egui::Frame::NONE
        .fill(ui.visuals().extreme_bg_color)
        .inner_margin(6.0);
    let mut clicked = false;
    let scroll_end = std::mem::take(&mut core.console.scroll_end);
    frame.show(ui, |ui| {
        ui.set_min_size(ui.available_size());
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut sa = egui::ScrollArea::both()
            .auto_shrink([false, false])
            .stick_to_bottom(true);
        // the rows are chosen from this offset before it is clamped, so it has to be
        // about right: too far and only the input line is drawn for a frame
        let view_h = ui.available_height();
        if scroll_end {
            let bottom = row_h * (total as f32 + 1.0) - view_h;
            sa = sa.vertical_scroll_offset(bottom.max(0.0));
        }
        if let Some(f) = core.console.find.as_mut() {
            if let (true, Some(hit)) = (std::mem::take(&mut f.scroll), f.hit) {
                sa = sa.vertical_scroll_offset((row_h * hit as f32 - view_h / 2.0).max(0.0));
            }
        }
        let out = sa.show_rows(ui, row_h, total, |ui, range| {
            for r in range {
                if let Some((k, l)) = core.console.lines.get(r) {
                    let found = core.console.find.as_ref().and_then(|f| f.hit) == Some(r);
                    let text: egui::WidgetText = match k {
                        LineKind::Logo(i) if !found => logo_line(ui, *i, &font).into(),
                        _ => {
                            let c = colour(ui, *k);
                            let mut text = egui::RichText::new(l).font(font.clone()).color(c);
                            if found {
                                text = text.background_color(ui.visuals().selection.bg_fill);
                            }
                            text.into()
                        }
                    };
                    let resp = ui.add(egui::Label::new(text).extend());
                    clicked |= resp.clicked();
                    // selecting output ends a selection on the input line
                    if resp.drag_started() {
                        core.console.anchor = None;
                    }
                    resp.context_menu(|ui| extras::menu(ui, core));
                    continue;
                }
                let i = r - nlines;
                let Some((text, off)) = rows.get(i) else {
                    continue;
                };
                let color = colour(ui, LineKind::Input);
                let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.clone(), font.clone(), color));
                let w = galley.size().x + 12.0;
                let (rect, resp) = ui.allocate_exact_size(
                    egui::vec2(w.max(ui.available_width()), row_h),
                    egui::Sense::click_and_drag(),
                );
                clicked |= resp.clicked();
                // the prompt is two bytes; offsets below are into the input
                let x_of = |ui: &egui::Ui, at: usize| {
                    let end = 2 + at.saturating_sub(*off);
                    let pre = text.get(..end.min(text.len())).unwrap_or("");
                    ui.fonts_mut(|f| f.layout_no_wrap(pre.to_string(), font.clone(), color))
                        .size()
                        .x
                };
                let end = off + text.len() - 2;
                for (from, to) in selection
                    .into_iter()
                    .chain(pair.into_iter().flat_map(|(a, b)| [(a, a + 1), (b, b + 1)]))
                {
                    let (from, to) = (from.max(*off), to.min(end));
                    if from < to && core.console.search.is_none() {
                        let r = egui::Rect::from_min_max(
                            egui::pos2(rect.min.x + x_of(ui, from), rect.min.y),
                            egui::pos2(rect.min.x + x_of(ui, to), rect.max.y),
                        );
                        ui.painter()
                            .rect_filled(r, 0.0, ui.visuals().selection.bg_fill);
                    }
                }
                // the mouse places the cursor, and selects when dragged
                let pointer = ui.input(|i| i.pointer.interact_pos());
                let pressed = ui.input(|i| i.pointer.primary_pressed());
                let down = ui.input(|i| i.pointer.primary_down());
                if let Some(p) = pointer.filter(|_| core.console.search.is_none()) {
                    let here = pressed && resp.hovered();
                    let dragged_to =
                        core.console.selecting && p.y >= rect.top() && p.y < rect.bottom();
                    if here || dragged_to {
                        let chars = galley
                            .cursor_from_pos(egui::vec2(p.x - rect.min.x, 0.0))
                            .index;
                        let byte = text
                            .char_indices()
                            .nth(chars.into())
                            .map_or(text.len(), |(b, _)| b);
                        core.console.cursor = off + byte.saturating_sub(2);
                        if here {
                            core.console.anchor = Some(core.console.cursor);
                            core.console.selecting = true;
                        }
                    }
                }
                if !down {
                    core.console.selecting = false;
                }
                resp.context_menu(|ui| extras::menu(ui, core));
                ui.painter().galley(rect.min, galley.clone(), color);
                if i == crow {
                    let pre = text.get(..ccol.min(text.len())).unwrap_or("");
                    let x = ui
                        .fonts_mut(|f| f.layout_no_wrap(pre.to_string(), font.clone(), color))
                        .size()
                        .x;
                    let cw = ui.fonts_mut(|f| f.glyph_width(&font, 'M'));
                    let cr = egui::Rect::from_min_size(
                        rect.min + egui::vec2(x, 0.0),
                        egui::vec2(cw, row_h),
                    );
                    let cc = ui.visuals().text_cursor.stroke.color;
                    if focused && window_focused {
                        ui.painter().rect_filled(cr, 0.0, cc.gamma_multiply(0.6));
                    } else {
                        ui.painter().rect_stroke(
                            cr,
                            0.0,
                            egui::Stroke::new(1.0, cc),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
            }
        });
        let bg = ui.interact(out.inner_rect, id.with("bg"), egui::Sense::click());
        clicked |= bg.clicked();
        bg.context_menu(|ui| extras::menu(ui, core));
    });
    if clicked {
        ui.memory_mut(|m| m.request_focus(id));
    }
    focused && window_focused
}

/// Keys, typed text and pastes for the input line.
fn handle_keys(ui: &mut egui::Ui, core: &mut Core) {
    let events = ui.input(|i| i.events.clone());
    // Alt+B/F/D type a character too (on macOS Option+B is "∫"): drop it
    let mut skip_text = false;
    for ev in events {
        match ev {
            egui::Event::Text(t) => {
                if std::mem::take(&mut skip_text) {
                    continue;
                }
                apply(core, Op::Insert(t));
            }
            egui::Event::Paste(t) => apply(core, Op::Insert(t)),
            // selected output is copied by egui itself
            egui::Event::Copy => {
                if let Some(t) = core.console.selected_text() {
                    ui.ctx().copy_text(t);
                }
            }
            egui::Event::Cut => {
                if let Some(t) = core.console.cut() {
                    ui.ctx().copy_text(t);
                }
            }
            egui::Event::Key {
                key: egui::Key::Escape,
                pressed: true,
                ..
            } if core.console.find.is_some() => core.console.find = None,
            egui::Event::Key {
                key: egui::Key::F,
                pressed: true,
                modifiers,
                ..
            } if modifiers.command && modifiers.shift => core.console.open_find(),
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                skip_text = false;
                if let Some(op) = op_for_key(key, modifiers) {
                    skip_text = modifiers.alt
                        && matches!(op, Op::WordLeft | Op::WordRight | Op::KillWordForward);
                    apply(core, op);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rxc_engine::Env;

    fn core() -> Core {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        Core::new(
            Env {
                lib_dirs: vec![root.join("runtime/lib")],
            },
            None,
        )
    }

    fn typed(c: &mut Core, s: &str) {
        apply(c, Op::Insert(s.to_string()));
    }

    fn texts(c: &Core) -> Vec<String> {
        c.console.lines.iter().map(|(_, l)| l.clone()).collect()
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_path_can_be_typed() {
        let mut c = core();
        for line in [
            r"file dirname D:\tools\new\inv.ps",
            r"file dirname D:/tools/new/inv.ps",
            r#"file dirname "D:\tools\new\inv.ps""#,
        ] {
            typed(&mut c, line);
            submit(&mut c);
            let t = texts(&c);
            assert_eq!(
                t[t.len() - 2..],
                [format!("% {line}"), "D:/tools/new".into()]
            );
        }
        // the last `\` does not hide the quote
        assert!(complete(&mut c, r#"cd "D:\my cells\""#));
        // recalled as it was typed
        assert!(c
            .console
            .history
            .iter()
            .any(|h| h.contains(r"D:\tools\new")));
    }

    #[test]
    fn line_editing() {
        let mut k = Console::default();
        k.insert("puts hello world");
        assert_eq!(k.cursor, k.input.len());
        k.edit(&Op::WordLeft);
        assert_eq!(&k.input[k.cursor..], "world");
        k.edit(&Op::WordLeft);
        k.edit(&Op::Left);
        k.edit(&Op::Right);
        assert_eq!(&k.input[k.cursor..], "hello world");
        k.edit(&Op::KillEnd);
        assert_eq!(k.input, "puts ");
        k.edit(&Op::Yank);
        assert_eq!(k.input, "puts hello world");
        k.edit(&Op::KillWord);
        assert_eq!(k.input, "puts hello ");
        k.edit(&Op::Home);
        assert_eq!(k.cursor, 0);
        k.edit(&Op::WordRight);
        assert_eq!(k.cursor, 4);
        k.edit(&Op::End);
        k.edit(&Op::Backspace);
        assert_eq!(k.input, "puts hello");
        k.edit(&Op::KillWordBack);
        assert_eq!(k.input, "puts ");
        k.edit(&Op::KillStart);
        assert_eq!(k.input, "");
        // characters beyond ASCII move as one
        k.insert("aé€b");
        k.edit(&Op::Left);
        k.edit(&Op::Left);
        k.edit(&Op::Backspace);
        assert_eq!(k.input, "a€b");
        k.edit(&Op::Delete);
        assert_eq!(k.input, "ab");
        // a cursor set from outside past the end is safe
        k.cursor = 99;
        k.edit(&Op::Left);
        assert_eq!(k.cursor, 1);
        // Home/End stay on the current line of a multi-line command
        k.set_input("if {1} {\n  puts x\n}");
        k.cursor = 12;
        k.edit(&Op::Home);
        assert_eq!(k.cursor, 9);
        k.edit(&Op::End);
        assert_eq!(k.cursor, 17);
    }

    #[test]
    fn keys_map_to_edits() {
        let none = egui::Modifiers::default();
        let ctrl = egui::Modifiers { ctrl: true, ..none };
        let alt = egui::Modifiers { alt: true, ..none };
        assert_eq!(op_for_key(egui::Key::A, ctrl), Some(Op::Home));
        assert_eq!(op_for_key(egui::Key::E, ctrl), Some(Op::End));
        assert_eq!(op_for_key(egui::Key::K, ctrl), Some(Op::KillEnd));
        assert_eq!(op_for_key(egui::Key::U, ctrl), Some(Op::KillStart));
        assert_eq!(op_for_key(egui::Key::W, ctrl), Some(Op::KillWord));
        assert_eq!(op_for_key(egui::Key::C, ctrl), Some(Op::Cancel));
        assert_eq!(op_for_key(egui::Key::L, ctrl), Some(Op::Clear));
        assert_eq!(op_for_key(egui::Key::R, ctrl), Some(Op::SearchBack));
        assert_eq!(op_for_key(egui::Key::B, alt), Some(Op::WordLeft));
        assert_eq!(op_for_key(egui::Key::F, alt), Some(Op::WordRight));
        assert_eq!(op_for_key(egui::Key::Enter, none), Some(Op::Enter));
        let shift = egui::Modifiers {
            shift: true,
            ..none
        };
        assert_eq!(op_for_key(egui::Key::Enter, shift), Some(Op::Newline));
        assert_eq!(op_for_key(egui::Key::Tab, none), Some(Op::Tab));
        assert_eq!(op_for_key(egui::Key::A, none), None);
    }

    #[test]
    fn history_prefix_search_and_reverse_search() {
        let mut c = core();
        for cmd in ["set a 1", "puts one", "set b 2", "puts two"] {
            typed(&mut c, cmd);
            apply(&mut c, Op::Enter);
        }
        assert_eq!(c.console.history.len(), 4);
        // Up with nothing typed: every entry, newest first
        apply(&mut c, Op::Up);
        assert_eq!(c.console.input, "puts two");
        // Up with a prefix: only entries starting with it
        apply(&mut c, Op::Cancel);
        typed(&mut c, "set");
        apply(&mut c, Op::Up);
        assert_eq!(c.console.input, "set b 2");
        apply(&mut c, Op::Up);
        assert_eq!(c.console.input, "set a 1");
        apply(&mut c, Op::Up);
        assert_eq!(c.console.input, "set a 1", "no older match: stays");
        apply(&mut c, Op::Down);
        assert_eq!(c.console.input, "set b 2");
        apply(&mut c, Op::Down);
        assert_eq!(c.console.input, "set", "back to what was typed");
        // Ctrl+R: entries containing the query
        apply(&mut c, Op::Cancel);
        apply(&mut c, Op::SearchBack);
        typed(&mut c, "o");
        assert_eq!(c.console.search_text(), "puts two");
        apply(&mut c, Op::SearchBack);
        assert_eq!(c.console.search_text(), "puts one");
        typed(&mut c, "n");
        assert_eq!(c.console.search_text(), "puts one");
        apply(&mut c, Op::Abort);
        assert!(c.console.search.is_none());
        assert_eq!(c.console.input, "");
        apply(&mut c, Op::SearchBack);
        typed(&mut c, "b 2");
        apply(&mut c, Op::Escape);
        assert_eq!(c.console.input, "set b 2");
        // Enter in a search runs the entry found
        apply(&mut c, Op::Cancel);
        apply(&mut c, Op::SearchBack);
        typed(&mut c, "two");
        apply(&mut c, Op::Enter);
        assert_eq!(texts(&c).last().map(String::as_str), Some("two"));
    }

    #[test]
    fn history_persists() {
        let dir = std::env::temp_dir().join(format!("rxc-console-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("sub").join(HISTORY_FILE);
        let mut c = core();
        c.console.attach_history(Some(file.clone()));
        typed(&mut c, "set x {a\\b}");
        apply(&mut c, Op::Enter);
        typed(&mut c, "if {1} {");
        apply(&mut c, Op::Enter);
        typed(&mut c, "set y 2}");
        apply(&mut c, Op::Enter);
        assert!(file.exists());
        let mut d = core();
        d.console.attach_history(Some(file.clone()));
        assert_eq!(
            d.console.history,
            vec!["set x {a\\b}", "if {1} {\nset y 2}"]
        );
        // capped, and rewritten whole (no temporary files left)
        let many: Vec<String> = (0..MAX_HISTORY + 50).map(|i| format!("puts {i}")).collect();
        save_history(&file, &many).unwrap();
        let back = load_history(&file);
        assert_eq!(back.len(), MAX_HISTORY);
        assert_eq!(
            back.last().map(String::as_str),
            Some(&*format!("puts {}", MAX_HISTORY + 49))
        );
        let n = std::fs::read_dir(file.parent().unwrap()).unwrap().count();
        assert_eq!(n, 1);
        assert_eq!(decode_entry(&encode_entry("a\\n\nb\r")), "a\\n\nb\r");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(config_dir().is_some() || std::env::var_os("HOME").is_none());
    }

    #[test]
    fn completion() {
        let mut c = core();
        let (start, cands) = completions(&mut c, "xcircuit::pa", 12);
        assert_eq!(start, 0);
        assert!(cands.contains(&"xcircuit::page".to_string()), "{cands:?}");
        assert!(
            cands.contains(&"xcircuit::parameter".to_string()),
            "{cands:?}"
        );
        assert!(cands.iter().all(|s| s.starts_with("xcircuit::pa")));
        // inside brackets
        let (start, cands) = completions(&mut c, "set n [xcircuit::pa", 19);
        assert_eq!(start, 7);
        assert!(cands.contains(&"xcircuit::page".to_string()));
        // option keywords from the catalog
        let (_, cands) = completions(&mut c, "xcircuit::page l", 16);
        assert_eq!(cands, vec!["label", "links", "list", "load"]);
        let (_, cands) = completions(&mut c, "parameter s", 11);
        assert_eq!(cands, vec!["set"]);
        // variables
        c.eval("set rxcTestVariable 1; set rxcTestOther 2").unwrap();
        let (start, cands) = completions(&mut c, "puts $rxcTest", 13);
        assert_eq!(start, 5);
        assert_eq!(cands, vec!["$rxcTestOther", "$rxcTestVariable"]);
        // Tab inserts the common start, then completes a single match
        typed(&mut c, "puts $rxcTestV");
        apply(&mut c, Op::Tab);
        assert_eq!(c.console.input, "puts $rxcTestVariable ");
        apply(&mut c, Op::Cancel);
        typed(&mut c, "puts $rxcT");
        apply(&mut c, Op::Tab);
        assert_eq!(c.console.input, "puts $rxcTest");
        let before = c.console.lines.len();
        apply(&mut c, Op::Tab);
        assert!(
            c.console.lines.len() > before,
            "a second Tab lists the candidates"
        );
        // file names after source
        let dir = std::env::temp_dir().join(format!("rxc-console-files-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("subdir")).unwrap();
        std::fs::write(dir.join("script.tcl"), "").unwrap();
        let d = dir.to_string_lossy().replace('\\', "/");
        let line = format!("source {d}/s");
        let (_, cands) = completions(&mut c, &line, line.len());
        assert_eq!(
            cands,
            vec![format!("{d}/script.tcl"), format!("{d}/subdir/")]
        );
        let line = format!("page load {d}/sc");
        let (_, cands) = completions(&mut c, &line, line.len());
        assert_eq!(cands, vec![format!("{d}/script.tcl")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn continuation_cancel_clear_and_truncation() {
        let mut c = core();
        typed(&mut c, "set s 0; foreach i {1 2 3} {");
        apply(&mut c, Op::Enter);
        assert_eq!(
            c.console.input, "set s 0; foreach i {1 2 3} {\n",
            "incomplete: continues"
        );
        let (rows, crow, _) = input_rows(&c.console);
        assert_eq!(rows.len(), 2);
        assert!(rows[1].0.starts_with("> "));
        assert_eq!(crow, 1);
        typed(&mut c, "incr s $i}");
        apply(&mut c, Op::Enter);
        typed(&mut c, "set s");
        apply(&mut c, Op::Enter);
        let t = texts(&c);
        assert!(
            t.contains(&"% set s 0; foreach i {1 2 3} {".to_string()),
            "{t:?}"
        );
        assert!(t.contains(&"> incr s $i}".to_string()), "{t:?}");
        assert_eq!(t.last().map(String::as_str), Some("6"));
        // Ctrl+C drops the line
        typed(&mut c, "puts never");
        apply(&mut c, Op::Cancel);
        assert_eq!(c.console.input, "");
        assert_eq!(texts(&c).last().map(String::as_str), Some("% puts never^C"));
        // long output is cut
        typed(&mut c, "string repeat \"x\\n\" 500");
        apply(&mut c, Op::Enter);
        let last = texts(&c).last().cloned().unwrap_or_default();
        assert!(
            last.starts_with("… (") && last.ends_with("more lines)"),
            "{last}"
        );
        // puts output and errors are told apart
        typed(&mut c, "puts out");
        apply(&mut c, Op::Enter);
        assert!(c
            .console
            .lines
            .contains(&(LineKind::Output, "out".to_string())));
        typed(&mut c, "error bad");
        apply(&mut c, Op::Enter);
        assert_eq!(
            c.console.lines.last(),
            Some(&(LineKind::Error, "bad".to_string()))
        );
        // Ctrl+L clears the scrollback
        apply(&mut c, Op::Clear);
        assert!(c.console.lines.is_empty());
        // the console drives the drawing
        typed(&mut c, "polygon make box {0 0} {64 64}");
        apply(&mut c, Op::Enter);
        assert!(
            c.console.lines.iter().all(|(k, _)| *k != LineKind::Error),
            "{:?}",
            c.console.lines
        );
    }

    /// File > Terminal holds the Tcl console and the shell; the old path still runs
    /// the console.
    #[test]
    fn terminal_submenu_and_alias() {
        use crate::menus;
        let entries = menus::entries();
        let tree = menus::tree(&entries);
        let file = tree.iter().find(|n| n.label == "File").unwrap();
        assert!(file.children.iter().all(|n| n.label != "Tcl Console"));
        let term = file
            .children
            .iter()
            .find(|n| n.label == "Terminal")
            .unwrap();
        let labels: Vec<&str> = term.children.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(labels, vec!["Tcl Console", "Shell"]);
        let console = entries
            .iter()
            .find(|e| e.path == menus::TCL_CONSOLE_ENTRY)
            .unwrap();
        assert!(console.catalog);
        assert_eq!(
            menus::engine_function(menus::TCL_CONSOLE_ENTRY),
            Some("Prompt")
        );
        let mut c = core();
        c.run_menu("File > Tcl Console").unwrap();
        assert!(c.console.open);
        c.console.open = false;
        c.run_menu(menus::TCL_CONSOLE_ENTRY).unwrap();
        assert!(c.console.open);
        assert!(!c.terminal.open);
        c.run_menu(menus::SHELL_ENTRY).unwrap();
        assert!(c.terminal.open);
        // the shell starts only when its window is drawn
        assert!(!c.terminal.running());
    }
}

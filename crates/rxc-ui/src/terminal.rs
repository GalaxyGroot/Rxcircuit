// SPDX-License-Identifier: MIT
//! The shell terminal window (File > Terminal > Shell): a terminal emulator running
//! the user's shell (`$SHELL`, else `/bin/zsh` or `/bin/bash`; `powershell.exe` or
//! `cmd.exe` through ConPTY on Windows) in the current directory, with the directory
//! of the `rxcircuit` program first on `PATH` (so `rxcircuit convert ...` runs this
//! Rxcircuit).
//!
//! The shell is a separate process: unlike the Tcl console it does not act on the open
//! drawing (the window is titled "Terminal (shell)"). Closing the window ends the shell,
//! and so does quitting Rxcircuit.
//!
//! The emulation (escape sequences, grid, scrollback, selection) and the PTY are
//! `alacritty_terminal`'s; this module draws its grid with egui and turns keys into the
//! bytes a terminal sends.

use eframe::egui;

#[cfg(not(target_arch = "wasm32"))]
mod symbols;

/// The terminal window's state (in [`crate::Core`]).
#[derive(Default)]
pub struct TerminalPanel {
    pub open: bool,
    /// The terminal window has the keyboard (the main window's single-key shortcuts
    /// are off).
    pub wants_keys: bool,
    #[cfg(not(target_arch = "wasm32"))]
    session: Option<pty::Session>,
    /// Why the shell could not start.
    pub error: Option<String>,
}

impl TerminalPanel {
    /// End the shell (if one runs).
    pub fn stop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.session = None;
        }
    }

    /// Whether a shell is running.
    pub fn running(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.session.as_ref().is_some_and(|s| !s.exited())
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }
}

/// Draw the terminal window.
pub fn show(ctx: &egui::Context, panel: &mut TerminalPanel) {
    if !panel.open {
        panel.stop();
        panel.error = None;
        if panel.wants_keys {
            panel.wants_keys = false;
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        return;
    }
    let mut open = true;
    let mut keys = false;
    crate::window::host(
        ctx,
        "rxc-terminal",
        "Terminal (shell)",
        [720.0, 440.0],
        &mut open,
        |ui| keys = body(ui, panel),
    );
    if !open {
        panel.open = false;
        panel.stop();
        panel.error = None;
        keys = false;
    }
    if keys != panel.wants_keys {
        panel.wants_keys = keys;
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

#[cfg(target_arch = "wasm32")]
fn body(ui: &mut egui::Ui, _panel: &mut TerminalPanel) -> bool {
    ui.label("There is no shell terminal in the browser.");
    false
}

#[cfg(not(target_arch = "wasm32"))]
fn body(ui: &mut egui::Ui, panel: &mut TerminalPanel) -> bool {
    pty::body(ui, panel)
}

#[cfg(not(target_arch = "wasm32"))]
pub use pty::{shell_command, Session};

#[cfg(not(target_arch = "wasm32"))]
mod pty {
    use super::TerminalPanel;
    use alacritty_terminal::event::{Event, EventListener, WindowSize};
    use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
    use alacritty_terminal::grid::{Dimensions, Scroll};
    use alacritty_terminal::index::{Column, Line, Point, Side};
    use alacritty_terminal::selection::{Selection, SelectionType};
    use alacritty_terminal::sync::FairMutex;
    use alacritty_terminal::term::cell::Flags;
    use alacritty_terminal::term::{Config, Term, TermMode};
    use alacritty_terminal::tty;
    use alacritty_terminal::vte::ansi::{Color, CursorShape, Rgb};
    use eframe::egui;
    use std::borrow::Cow;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    /// Font size of the terminal text.
    const FONT_SIZE: f32 = 13.0;
    /// Lines of scrollback.
    const SCROLLBACK: usize = 10_000;
    /// Largest grid (columns, lines): a huge window still gets a sane terminal.
    const MAX_COLS: usize = 1000;
    const MAX_LINES: usize = 500;

    /// Grid size for `Term::new` / `Term::resize`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Size {
        cols: usize,
        lines: usize,
    }

    impl Dimensions for Size {
        fn total_lines(&self) -> usize {
            self.lines
        }
        fn screen_lines(&self) -> usize {
            self.lines
        }
        fn columns(&self) -> usize {
            self.cols
        }
    }

    /// Terminal events (from the PTY thread): replies go back to the shell, output
    /// repaints the window.
    #[derive(Clone)]
    struct Listener {
        sender: Arc<OnceLock<EventLoopSender>>,
        ctx: Option<egui::Context>,
        exited: Arc<AtomicBool>,
        size: Arc<Mutex<WindowSize>>,
        clipboard: Arc<Mutex<Option<String>>>,
    }

    impl Listener {
        fn write(&self, s: String) {
            if let Some(tx) = self.sender.get() {
                let _ = tx.send(Msg::Input(Cow::Owned(s.into_bytes())));
            }
        }
    }

    impl EventListener for Listener {
        fn send_event(&self, ev: Event) {
            match ev {
                Event::PtyWrite(s) => self.write(s),
                Event::ColorRequest(i, f) => {
                    let c = default_rgb(i, true);
                    self.write(f(Rgb {
                        r: c.r(),
                        g: c.g(),
                        b: c.b(),
                    }));
                }
                Event::TextAreaSizeRequest(f) => {
                    let s = self.size.lock().ok().map(|s| *s);
                    if let Some(s) = s {
                        self.write(f(s));
                    }
                }
                Event::ClipboardStore(_, t) => {
                    if let Ok(mut c) = self.clipboard.lock() {
                        *c = Some(t);
                    }
                }
                Event::ChildExit(_) | Event::Exit => {
                    self.exited.store(true, Ordering::SeqCst);
                }
                _ => {}
            }
            if let Some(ctx) = &self.ctx {
                ctx.request_repaint();
            }
        }
    }

    /// A running shell: its terminal state and the PTY thread.
    pub struct Session {
        term: Arc<FairMutex<Term<Listener>>>,
        sender: EventLoopSender,
        thread: Option<std::thread::JoinHandle<()>>,
        exited: Arc<AtomicBool>,
        size: Size,
        wsize: Arc<Mutex<WindowSize>>,
        clipboard: Arc<Mutex<Option<String>>>,
        /// Modifiers of the last key (Alt+letter off macOS sends ESC + letter).
        last_alt: bool,
    }

    /// The shell to run: program, arguments and extra environment. The directory of
    /// `rxcircuit` (`$RXCIRCUIT_BIN`) goes first on `PATH` after the shell's own start-up
    /// files ran (they often put other directories first): zsh starts as a login shell
    /// with `ZDOTDIR` on start-up files that run the user's and then change `PATH`;
    /// bash gets such an rc file; fish an init command; other shells change `PATH`
    /// in a login shell that then becomes an interactive one.
    pub fn shell_command() -> (String, Vec<String>, Vec<(String, String)>) {
        #[cfg(windows)]
        {
            let ps = std::env::var_os("SystemRoot")
                .map(|r| {
                    std::path::PathBuf::from(r)
                        .join("System32\\WindowsPowerShell\\v1.0\\powershell.exe")
                })
                .filter(|p| p.exists());
            match ps {
                Some(p) => (
                    p.to_string_lossy().into_owned(),
                    vec!["-NoLogo".into()],
                    Vec::new(),
                ),
                None => (
                    std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()),
                    Vec::new(),
                    Vec::new(),
                ),
            }
        }
        #[cfg(not(windows))]
        {
            let shell = std::env::var("SHELL")
                .ok()
                .filter(|s| !s.is_empty() && std::path::Path::new(s).exists())
                .or_else(|| {
                    ["/bin/zsh", "/bin/bash", "/bin/sh"]
                        .iter()
                        .find(|p| std::path::Path::new(p).exists())
                        .map(|p| p.to_string())
                })
                .unwrap_or_else(|| "/bin/sh".into());
            let name = shell.rsplit('/').next().unwrap_or("").to_string();
            const PREPEND: &str = "PATH=\"$RXCIRCUIT_BIN${PATH:+:$PATH}\"; export PATH\n";
            match name.as_str() {
                "zsh" => {
                    if let Some(dir) = start_files(&[
                        (".zshenv", zsh_file(".zshenv", "")),
                        (".zprofile", zsh_file(".zprofile", "")),
                        (
                            ".zshrc",
                            zsh_file(
                                ".zshrc",
                                &format!("{PREPEND}ZDOTDIR=\"$RXC_USER_ZDOTDIR\"\n"),
                            ),
                        ),
                    ]) {
                        let user = std::env::var("ZDOTDIR")
                            .ok()
                            .filter(|d| !d.is_empty())
                            .or_else(|| std::env::var("HOME").ok())
                            .unwrap_or_default();
                        return (
                            shell,
                            vec!["-l".into()],
                            vec![
                                ("ZDOTDIR".into(), dir.to_string_lossy().into_owned()),
                                ("RXC_USER_ZDOTDIR".into(), user),
                            ],
                        );
                    }
                }
                "bash" => {
                    let rc = format!(
                        "[ -f /etc/profile ] && . /etc/profile\n\
                         for f in ~/.bash_profile ~/.bash_login ~/.profile; do\n  \
                         if [ -f \"$f\" ]; then . \"$f\"; break; fi\ndone\n{PREPEND}"
                    );
                    if let Some(dir) = start_files(&[("bashrc", rc)]) {
                        let rc = dir.join("bashrc").to_string_lossy().into_owned();
                        return (shell, vec!["--rcfile".into(), rc, "-i".into()], Vec::new());
                    }
                }
                "fish" => {
                    return (
                        shell,
                        vec![
                            "-l".into(),
                            "-C".into(),
                            "set -gx PATH $RXCIRCUIT_BIN $PATH".into(),
                        ],
                        Vec::new(),
                    );
                }
                _ => {}
            }
            match name.as_str() {
                "zsh" | "bash" | "sh" | "dash" | "ksh" | "mksh" => {
                    let script = format!("{}exec \"$0\" -i", PREPEND.replace('\n', "; "));
                    (
                        shell.clone(),
                        vec!["-l".into(), "-c".into(), script, shell],
                        Vec::new(),
                    )
                }
                // another shell: as it is (PATH from the environment)
                _ => (shell, vec!["-l".into()], Vec::new()),
            }
        }
    }

    /// A zsh start-up file that runs the user's own (from `$RXC_USER_ZDOTDIR`), then
    /// `after`.
    #[cfg(not(windows))]
    fn zsh_file(name: &str, after: &str) -> String {
        format!(
            "_rxc_dir=\"$ZDOTDIR\"\nZDOTDIR=\"$RXC_USER_ZDOTDIR\"\n\
             [ -f \"$ZDOTDIR/{name}\" ] && . \"$ZDOTDIR/{name}\"\n\
             RXC_USER_ZDOTDIR=\"$ZDOTDIR\"\nZDOTDIR=\"$_rxc_dir\"\nunset _rxc_dir\n{after}"
        )
    }

    /// Write shell start-up files into a private temporary directory.
    #[cfg(not(windows))]
    fn start_files(files: &[(&str, String)]) -> Option<std::path::PathBuf> {
        let dir = std::env::temp_dir().join(format!("rxcircuit-shell-{}", std::process::id()));
        std::fs::create_dir_all(&dir).ok()?;
        for (name, text) in files {
            std::fs::write(dir.join(name), text).ok()?;
        }
        Some(dir)
    }

    /// The directory to put first on `PATH`: the running program's when it is called
    /// `rxcircuit`, otherwise (in the macOS app it is `rxcircuit-bin`, next to the
    /// `Rxcircuit` launcher, which is the same name on a case-insensitive disk) a
    /// private directory with a `rxcircuit` script running it.
    fn rxcircuit_dir() -> Option<std::path::PathBuf> {
        let exe = std::env::current_exe().ok()?;
        let dir = exe.parent()?.to_path_buf();
        let named = exe
            .file_stem()
            .is_some_and(|n| n.to_string_lossy() == "rxcircuit");
        if named || cfg!(windows) {
            return Some(dir);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let wrap = std::env::temp_dir()
                .join(format!("rxcircuit-shell-{}", std::process::id()))
                .join("bin");
            let script = wrap.join("rxcircuit");
            let quoted = exe.to_string_lossy().replace('\'', "'\\''");
            let made = std::fs::create_dir_all(&wrap)
                .and_then(|_| {
                    std::fs::write(&script, format!("#!/bin/sh\nexec '{quoted}' \"$@\"\n"))
                })
                .and_then(|_| {
                    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
                });
            if made.is_ok() {
                return Some(wrap);
            }
        }
        Some(dir)
    }

    /// `PATH` with the directory of `rxcircuit` first ([`rxcircuit_dir`]).
    fn path_with_exe() -> (Option<String>, String) {
        let dir = rxcircuit_dir();
        let old = std::env::var_os("PATH").unwrap_or_default();
        let mut parts: Vec<std::path::PathBuf> = dir.iter().cloned().collect();
        parts.extend(std::env::split_paths(&old).filter(|p| Some(p) != dir.as_ref()));
        let path = std::env::join_paths(parts)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| old.to_string_lossy().into_owned());
        (dir.map(|d| d.to_string_lossy().into_owned()), path)
    }

    impl Session {
        /// Start `cmd` (default: the user's shell, [`shell_command`]) in a terminal of
        /// `cols` x `lines` cells. `ctx` is repainted when the shell writes.
        pub fn spawn(
            cmd: Option<(String, Vec<String>)>,
            cols: usize,
            lines: usize,
            cell: (u16, u16),
            ctx: Option<egui::Context>,
        ) -> Result<Session, String> {
            let size = Size {
                cols: cols.clamp(2, MAX_COLS),
                lines: lines.clamp(1, MAX_LINES),
            };
            let wsize = WindowSize {
                num_lines: size.lines as u16,
                num_cols: size.cols as u16,
                cell_width: cell.0.max(1),
                cell_height: cell.1.max(1),
            };
            let (program, args, extra) = match cmd {
                Some((p, a)) => (p, a, Vec::new()),
                None => shell_command(),
            };
            let (bin, path) = path_with_exe();
            let mut env = HashMap::new();
            env.insert("TERM".to_string(), "xterm-256color".to_string());
            env.insert("COLORTERM".to_string(), "truecolor".to_string());
            env.insert("TERM_PROGRAM".to_string(), "Rxcircuit".to_string());
            env.insert("PATH".to_string(), path);
            env.insert("RXCIRCUIT_BIN".to_string(), bin.unwrap_or_default());
            env.extend(extra);
            // (Windows has one more field: escape_args, false)
            let mut opts = tty::Options::default();
            opts.shell = Some(tty::Shell::new(program.clone(), args));
            opts.working_directory = std::env::current_dir().ok();
            opts.drain_on_exit = true;
            opts.env = env;
            let pty = tty::new(&opts, wsize, 0)
                .map_err(|e| format!("cannot start the shell {program}: {e}"))?;
            let sender_slot = Arc::new(OnceLock::new());
            let exited = Arc::new(AtomicBool::new(false));
            let shared_size = Arc::new(Mutex::new(wsize));
            let clipboard = Arc::new(Mutex::new(None));
            let listener = Listener {
                sender: sender_slot.clone(),
                ctx,
                exited: exited.clone(),
                size: shared_size.clone(),
                clipboard: clipboard.clone(),
            };
            let config = Config {
                scrolling_history: SCROLLBACK,
                ..Config::default()
            };
            let term = Arc::new(FairMutex::new(Term::new(config, &size, listener.clone())));
            let ev = EventLoop::new(term.clone(), listener, pty, true, false)
                .map_err(|e| format!("cannot start the terminal: {e}"))?;
            let sender = ev.channel();
            let _ = sender_slot.set(sender.clone());
            let handle = ev.spawn();
            let flag = exited.clone();
            // the PTY thread ends when the shell exits or on Shutdown; mark it then
            let thread = std::thread::Builder::new()
                .name("rxc-terminal-wait".into())
                .spawn(move || {
                    let _ = handle.join();
                    flag.store(true, Ordering::SeqCst);
                })
                .map_err(|e| format!("cannot start the terminal: {e}"))?;
            Ok(Session {
                term,
                sender,
                thread: Some(thread),
                exited,
                size,
                wsize: shared_size,
                clipboard,
                last_alt: false,
            })
        }

        /// The shell has ended.
        pub fn exited(&self) -> bool {
            self.exited.load(Ordering::SeqCst)
        }

        /// Send bytes to the shell.
        pub fn write(&self, b: Vec<u8>) {
            if !b.is_empty() {
                let _ = self.sender.send(Msg::Input(Cow::Owned(b)));
            }
        }

        /// The visible text of the terminal (lines without trailing blanks).
        pub fn screen_text(&self) -> String {
            let term = self.term.lock();
            let mut rows: Vec<String> = vec![String::new(); term.screen_lines()];
            for c in term.grid().display_iter() {
                let r = c.point.line.0 + term.grid().display_offset() as i32;
                if let Some(row) = usize::try_from(r).ok().and_then(|r| rows.get_mut(r)) {
                    if !c.cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                        row.push(c.cell.c);
                    }
                }
            }
            let mut t = String::new();
            for r in rows {
                t.push_str(r.trim_end());
                t.push('\n');
            }
            t
        }

        fn resize(&mut self, cols: usize, lines: usize, cell: (u16, u16)) {
            let size = Size {
                cols: cols.clamp(2, MAX_COLS),
                lines: lines.clamp(1, MAX_LINES),
            };
            if size == self.size {
                return;
            }
            self.size = size;
            let ws = WindowSize {
                num_lines: size.lines as u16,
                num_cols: size.cols as u16,
                cell_width: cell.0.max(1),
                cell_height: cell.1.max(1),
            };
            if let Ok(mut s) = self.wsize.lock() {
                *s = ws;
            }
            self.term.lock().resize(size);
            let _ = self.sender.send(Msg::Resize(ws));
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            // the PTY thread hangs up the shell (SIGHUP) when it stops
            let _ = self.sender.send(Msg::Shutdown);
            if let Some(t) = self.thread.take() {
                let until = Instant::now() + Duration::from_millis(500);
                while !t.is_finished() && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(5));
                }
                if t.is_finished() {
                    let _ = t.join();
                }
            }
        }
    }

    /// xterm's 256 colours (and the default foreground, background and cursor).
    fn default_rgb(i: usize, dark: bool) -> egui::Color32 {
        const ANSI: [(u8, u8, u8); 16] = [
            (0x1d, 0x1f, 0x21),
            (0xcc, 0x66, 0x66),
            (0xb5, 0xbd, 0x68),
            (0xf0, 0xc6, 0x74),
            (0x81, 0xa2, 0xbe),
            (0xb2, 0x94, 0xbb),
            (0x8a, 0xbe, 0xb7),
            (0xc5, 0xc8, 0xc6),
            (0x66, 0x66, 0x66),
            (0xd5, 0x4e, 0x53),
            (0xb9, 0xca, 0x4a),
            (0xe7, 0xc5, 0x47),
            (0x7a, 0xa6, 0xda),
            (0xc3, 0x97, 0xd8),
            (0x70, 0xc0, 0xb1),
            (0xea, 0xea, 0xea),
        ];
        let (fg, bg) = if dark {
            ((0xd8, 0xd8, 0xd8), (0x1e, 0x1e, 0x1e))
        } else {
            ((0x20, 0x20, 0x20), (0xfc, 0xfc, 0xfc))
        };
        let rgb = |c: (u8, u8, u8)| egui::Color32::from_rgb(c.0, c.1, c.2);
        match i {
            0..=15 => ANSI.get(i).map_or(rgb(fg), |c| rgb(*c)),
            16..=231 => {
                let n = i - 16;
                let v = |x: usize| if x == 0 { 0 } else { (x * 40 + 55) as u8 };
                egui::Color32::from_rgb(v(n / 36), v((n / 6) % 6), v(n % 6))
            }
            232..=255 => {
                let g = ((i - 232) * 10 + 8) as u8;
                egui::Color32::from_rgb(g, g, g)
            }
            257 => rgb(bg),
            // dim colours
            259..=266 => ANSI
                .get(i - 259)
                .map_or(rgb(fg), |c| rgb(*c))
                .gamma_multiply(0.66),
            268 => rgb(fg).gamma_multiply(0.66),
            _ => rgb(fg),
        }
    }

    /// The colour of a cell colour, with the terminal's own palette changes.
    fn resolve(
        c: Color,
        colors: &alacritty_terminal::term::color::Colors,
        bold: bool,
        dark: bool,
    ) -> egui::Color32 {
        let idx = match c {
            Color::Spec(rgb) => return egui::Color32::from_rgb(rgb.r, rgb.g, rgb.b),
            // bold text in one of the 8 basic colours shows in its bright variant
            Color::Named(n) if bold && (n as usize) < 8 => n as usize + 8,
            Color::Named(n) => n as usize,
            Color::Indexed(i) => i as usize,
        };
        match colors[idx] {
            Some(rgb) => egui::Color32::from_rgb(rgb.r, rgb.g, rgb.b),
            None => default_rgb(idx, dark),
        }
    }

    /// The bytes a key sends (xterm), or None.
    pub(super) fn key_bytes(key: egui::Key, m: egui::Modifiers, mode: TermMode) -> Option<Vec<u8>> {
        use egui::Key as K;
        let app = mode.contains(TermMode::APP_CURSOR);
        let modn = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.ctrl);
        let csi = |c: char| -> Vec<u8> {
            if modn > 1 {
                format!("\x1b[1;{modn}{c}").into_bytes()
            } else if app {
                format!("\x1bO{c}").into_bytes()
            } else {
                format!("\x1b[{c}").into_bytes()
            }
        };
        let tilde = |n: u8| -> Vec<u8> {
            if modn > 1 {
                format!("\x1b[{n};{modn}~").into_bytes()
            } else {
                format!("\x1b[{n}~").into_bytes()
            }
        };
        let esc = |mut b: Vec<u8>| {
            if m.alt {
                b.insert(0, 0x1b);
            }
            b
        };
        Some(match key {
            K::Enter => esc(b"\r".to_vec()),
            K::Backspace if m.ctrl => esc(vec![0x08]),
            K::Backspace => esc(vec![0x7f]),
            K::Tab if m.shift => b"\x1b[Z".to_vec(),
            K::Tab => b"\t".to_vec(),
            K::Escape => vec![0x1b],
            K::ArrowUp => csi('A'),
            K::ArrowDown => csi('B'),
            K::ArrowRight => csi('C'),
            K::ArrowLeft => csi('D'),
            K::Home => csi('H'),
            K::End => csi('F'),
            K::Insert => tilde(2),
            K::Delete => tilde(3),
            K::PageUp => tilde(5),
            K::PageDown => tilde(6),
            K::F1 => b"\x1bOP".to_vec(),
            K::F2 => b"\x1bOQ".to_vec(),
            K::F3 => b"\x1bOR".to_vec(),
            K::F4 => b"\x1bOS".to_vec(),
            K::F5 => tilde(15),
            K::F6 => tilde(17),
            K::F7 => tilde(18),
            K::F8 => tilde(19),
            K::F9 => tilde(20),
            K::F10 => tilde(21),
            K::F11 => tilde(23),
            K::F12 => tilde(24),
            k if m.ctrl && !m.mac_cmd => {
                let name = k.name();
                let b = match name {
                    "Space" => 0,
                    "[" | "OpenBracket" => 0x1b,
                    "\\" | "Backslash" => 0x1c,
                    "]" | "CloseBracket" => 0x1d,
                    "/" | "Slash" => 0x1f,
                    n if n.len() == 1 => {
                        let c = n.chars().next()?.to_ascii_uppercase();
                        if !c.is_ascii_uppercase() {
                            return None;
                        }
                        (c as u8) & 0x1f
                    }
                    _ => return None,
                };
                esc(vec![b])
            }
            _ => return None,
        })
    }

    /// Pasted text as the shell gets it (bracketed when it asked for that).
    fn paste_bytes(t: &str, mode: TermMode) -> Vec<u8> {
        if mode.contains(TermMode::BRACKETED_PASTE) {
            let t = t.replace(['\x1b', '\x03'], "");
            format!("\x1b[200~{t}\x1b[201~").into_bytes()
        } else {
            t.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
        }
    }

    /// The window's contents. Returns whether the terminal has the keyboard.
    pub(super) fn body(ui: &mut egui::Ui, panel: &mut TerminalPanel) -> bool {
        let id = egui::Id::unique("rxc-terminal-grid");
        let ctx = ui.ctx().clone();
        super::symbols::add_once(&ctx);
        let font = egui::FontId::monospace(FONT_SIZE);
        let (cw, ch) = ui.fonts_mut(|f| (f.glyph_width(&font, 'M'), f.row_height(&font)));
        let (cw, ch) = (cw.max(1.0), ch.max(1.0));
        let avail = if ctx.embed_viewports() {
            egui::vec2(640.0, 360.0)
        } else {
            ui.available_size()
        };
        let cols = ((avail.x - 8.0) / cw).floor().max(2.0) as usize;
        let lines = ((avail.y - 8.0) / ch).floor().max(1.0) as usize;
        let cell = (cw.round() as u16, ch.round() as u16);
        if let Some(e) = &panel.error {
            ui.colored_label(egui::Color32::from_rgb(200, 40, 40), e.as_str());
            if ui.button("Try again").clicked() {
                panel.error = None;
            }
            return false;
        }
        if panel.session.is_none() {
            match Session::spawn(None, cols, lines, cell, Some(ctx.clone())) {
                Ok(s) => panel.session = Some(s),
                Err(e) => {
                    panel.error = Some(e);
                    return false;
                }
            }
        }
        let Some(s) = panel.session.as_mut() else {
            return false;
        };
        s.resize(cols, lines, cell);
        let (rect, resp) = ui.allocate_exact_size(avail, egui::Sense::click_and_drag());
        let native = !ctx.embed_viewports();
        let window_focused = ui.input(|i| i.focused);
        if resp.clicked()
            || resp.drag_started()
            || (native && window_focused && !ui.memory(|m| m.has_focus(id)))
        {
            ui.memory_mut(|m| m.request_focus(id));
        }
        let focused = ui.memory(|m| m.has_focus(id));
        // the response's own id takes the focus, so focus with ours (the grid's id)
        let _ = resp.id;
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
        }
        let origin = rect.min + egui::vec2(4.0, 4.0);
        let cell_at = |p: egui::Pos2, offset: usize, size: Size| -> (Point, Side) {
            let x = ((p.x - origin.x) / cw).max(0.0);
            let col = (x.floor() as usize).min(size.cols.saturating_sub(1));
            let side = if x.fract() < 0.5 {
                Side::Left
            } else {
                Side::Right
            };
            let row = (((p.y - origin.y) / ch).floor().max(0.0) as usize)
                .min(size.lines.saturating_sub(1));
            (
                Point::new(Line(row as i32 - offset as i32), Column(col)),
                side,
            )
        };
        let exited = s.exited();
        // mouse: selection and scrolling
        {
            let mut term = s.term.lock();
            let offset = term.grid().display_offset();
            if let Some(p) = resp.interact_pointer_pos() {
                let (pt, side) = cell_at(p, offset, s.size);
                if resp.double_clicked() {
                    term.selection = Some(Selection::new(SelectionType::Semantic, pt, side));
                } else if resp.drag_started() {
                    term.selection = Some(Selection::new(SelectionType::Simple, pt, side));
                } else if resp.dragged() {
                    if let Some(sel) = term.selection.as_mut() {
                        sel.update(pt, side);
                    }
                } else if resp.clicked() {
                    term.selection = None;
                }
            }
            if resp.hovered() {
                let dy = ui.input(|i| i.smooth_scroll_delta.y);
                let n = (dy / ch).round() as i32;
                if n != 0 {
                    let mode = *term.mode();
                    if mode.contains(TermMode::ALT_SCREEN)
                        && mode.contains(TermMode::ALTERNATE_SCROLL)
                    {
                        let k = if n > 0 { "\x1bOA" } else { "\x1bOB" };
                        drop(term);
                        s.write(k.repeat(n.unsigned_abs() as usize).into_bytes());
                    } else {
                        term.scroll_display(Scroll::Delta(n));
                    }
                }
            }
        }
        if focused {
            keys(ui, s, exited);
        }
        if let Some(t) = s.clipboard.lock().ok().and_then(|mut c| c.take()) {
            ctx.copy_text(t);
        }
        if exited && focused && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            // start a new shell
            panel.session = None;
            ctx.request_repaint();
            return true;
        }
        paint(
            ui,
            s,
            rect,
            origin,
            (cw, ch),
            &font,
            focused && window_focused,
            exited,
        );
        focused && window_focused
    }

    /// Keys, typed text and pastes for the shell.
    fn keys(ui: &egui::Ui, s: &mut Session, exited: bool) {
        if exited {
            return;
        }
        let mac = cfg!(target_os = "macos");
        let events = ui.input(|i| i.events.clone());
        let mode = *s.term.lock().mode();
        let mut sent = false;
        for ev in events {
            match ev {
                egui::Event::Text(t) => {
                    let mut b = t.into_bytes();
                    if s.last_alt && !mac {
                        b.insert(0, 0x1b);
                    }
                    s.write(b);
                    sent = true;
                }
                egui::Event::Paste(t) => {
                    s.write(paste_bytes(&t, mode));
                    sent = true;
                }
                egui::Event::Copy => {
                    let sel = s
                        .term
                        .lock()
                        .selection_to_string()
                        .filter(|t| !t.is_empty());
                    match sel {
                        Some(t) => ui.ctx().copy_text(t),
                        // Ctrl+C off macOS arrives as Copy: interrupt when nothing is
                        // selected
                        None if !mac => {
                            s.write(vec![0x03]);
                            sent = true;
                        }
                        None => {}
                    }
                }
                egui::Event::Cut if !mac => {
                    s.write(vec![0x18]);
                    sent = true;
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    s.last_alt = modifiers.alt && !modifiers.ctrl;
                    // Shift+PageUp/PageDown scroll the scrollback
                    if modifiers.shift && matches!(key, egui::Key::PageUp | egui::Key::PageDown) {
                        let sc = if key == egui::Key::PageUp {
                            Scroll::PageUp
                        } else {
                            Scroll::PageDown
                        };
                        s.term.lock().scroll_display(sc);
                        continue;
                    }
                    // Ctrl+Shift+C copies off macOS
                    if !mac && modifiers.ctrl && modifiers.shift && key == egui::Key::C {
                        if let Some(t) = s.term.lock().selection_to_string() {
                            ui.ctx().copy_text(t);
                        }
                        continue;
                    }
                    if mac && modifiers.mac_cmd {
                        continue;
                    }
                    if let Some(b) = key_bytes(key, modifiers, mode) {
                        s.write(b);
                        sent = true;
                    }
                }
                _ => {}
            }
        }
        if sent {
            let mut t = s.term.lock();
            t.scroll_display(Scroll::Bottom);
            t.selection = None;
        }
    }

    fn paint(
        ui: &egui::Ui,
        s: &Session,
        rect: egui::Rect,
        origin: egui::Pos2,
        (cw, ch): (f32, f32),
        font: &egui::FontId,
        focused: bool,
        exited: bool,
    ) {
        let dark = ui.visuals().dark_mode;
        let painter = ui.painter_at(rect);
        let bg0 = default_rgb(257, dark);
        let fg0 = default_rgb(256, dark);
        painter.rect_filled(rect, 0.0, bg0);
        let term = s.term.lock();
        let content = term.renderable_content();
        let offset = content.display_offset as i32;
        let colors = content.colors;
        let sel = content.selection;
        let cursor = content.cursor;
        for c in content.display_iter {
            let flags = c.cell.flags;
            if flags.contains(Flags::WIDE_CHAR_SPACER)
                || flags.contains(Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let row = c.point.line.0 + offset;
            if row < 0 {
                continue;
            }
            let pos = origin + egui::vec2(c.point.column.0 as f32 * cw, row as f32 * ch);
            let width = if flags.contains(Flags::WIDE_CHAR) {
                2.0 * cw
            } else {
                cw
            };
            let bold = flags.contains(Flags::BOLD);
            let mut fg = resolve(c.cell.fg, colors, bold, dark);
            let mut bg = resolve(c.cell.bg, colors, false, dark);
            if flags.contains(Flags::DIM) {
                fg = fg.gamma_multiply(0.66);
            }
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if sel.is_some_and(|r| r.contains(c.point)) {
                bg = ui.visuals().selection.bg_fill;
                fg = ui.visuals().selection.stroke.color;
            }
            let cell_rect = egui::Rect::from_min_size(pos, egui::vec2(width, ch));
            if bg != bg0 {
                painter.rect_filled(cell_rect, 0.0, bg);
            }
            let is_cursor = focused
                && !exited
                && cursor.shape != CursorShape::Hidden
                && c.point == cursor.point;
            if is_cursor {
                painter.rect_filled(cell_rect, 0.0, fg0);
                fg = bg0;
            }
            if c.cell.c != ' ' && c.cell.c != '\t' && !flags.contains(Flags::HIDDEN) {
                let mut text = c.cell.c.to_string();
                if let Some(z) = c.cell.zerowidth() {
                    text.extend(z.iter());
                }
                painter.text(pos, egui::Align2::LEFT_TOP, text, font.clone(), fg);
            }
            if flags.intersects(Flags::UNDERLINE | Flags::DOUBLE_UNDERLINE | Flags::UNDERCURL) {
                let y = pos.y + ch - 1.5;
                painter.line_segment(
                    [egui::pos2(pos.x, y), egui::pos2(pos.x + width, y)],
                    egui::Stroke::new(1.0, fg),
                );
            }
            if flags.contains(Flags::STRIKEOUT) {
                let y = pos.y + ch / 2.0;
                painter.line_segment(
                    [egui::pos2(pos.x, y), egui::pos2(pos.x + width, y)],
                    egui::Stroke::new(1.0, fg),
                );
            }
        }
        // the cursor where it is not drawn as a filled cell
        let row = cursor.point.line.0 + offset;
        if !exited && cursor.shape != CursorShape::Hidden && row >= 0 && !focused {
            let pos = origin + egui::vec2(cursor.point.column.0 as f32 * cw, row as f32 * ch);
            let r = egui::Rect::from_min_size(pos, egui::vec2(cw, ch));
            painter.rect_stroke(
                r,
                0.0,
                egui::Stroke::new(1.0, fg0),
                egui::StrokeKind::Inside,
            );
        }
        if exited {
            let msg = "[the shell has ended: press Enter for a new one]";
            let pos = egui::pos2(origin.x, rect.max.y - ch - 4.0);
            painter.rect_filled(
                egui::Rect::from_min_size(pos, egui::vec2(rect.width(), ch)),
                0.0,
                bg0,
            );
            painter.text(
                pos,
                egui::Align2::LEFT_TOP,
                msg,
                font.clone(),
                egui::Color32::from_rgb(230, 160, 60),
            );
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Wait until the screen shows `want` (or 15 s pass).
        fn wait_for(s: &Session, want: &str) -> String {
            let until = Instant::now() + Duration::from_secs(15);
            loop {
                let t = s.screen_text();
                if t.contains(want) || Instant::now() > until {
                    return t;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        #[cfg(unix)]
        #[test]
        fn shell_output_reaches_the_grid() {
            if !std::path::Path::new("/bin/sh").exists() {
                eprintln!("no /bin/sh: skipped");
                return;
            }
            let cmd = (
                "/bin/sh".to_string(),
                vec!["-c".to_string(), "echo rxc-ok; sleep 2".to_string()],
            );
            let s = match Session::spawn(Some(cmd), 80, 24, (8, 16), None) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("cannot open a PTY here ({e}): skipped");
                    return;
                }
            };
            let t = wait_for(&s, "rxc-ok");
            assert!(t.contains("rxc-ok"), "screen: {t:?}");
            // typed input goes to the shell
            drop(s);
            let cmd = ("/bin/sh".to_string(), Vec::new());
            let Ok(s) = Session::spawn(Some(cmd), 400, 24, (8, 16), None) else {
                return;
            };
            s.write(b"echo \"$RXCIRCUIT_BIN\" rxc-$((40+2))\r".to_vec());
            let t = wait_for(&s, "rxc-42");
            assert!(t.contains("rxc-42"), "screen: {t:?}");
            let bin = rxcircuit_dir()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            assert!(
                t.replace('\n', "").contains(&bin) || bin.len() > 70,
                "screen: {t:?}"
            );
            s.write(b"exit\r".to_vec());
            let until = Instant::now() + Duration::from_secs(10);
            while !s.exited() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(s.exited());
        }

        #[cfg(windows)]
        #[test]
        fn shell_output_reaches_the_grid() {
            let comspec = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into());
            let cmd = (comspec, vec!["/C".to_string(), "echo rxc-ok".to_string()]);
            let s = match Session::spawn(Some(cmd), 80, 24, (8, 16), None) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("cannot open a ConPTY here ({e}): skipped");
                    return;
                }
            };
            let t = wait_for(&s, "rxc-ok");
            assert!(t.contains("rxc-ok"), "screen: {t:?}");
        }

        /// The user's own shell (profile and rc files run): `cargo test -- --ignored`.
        #[cfg(unix)]
        #[test]
        #[ignore]
        fn user_shell_starts_with_rxcircuit_first() {
            let Ok(s) = Session::spawn(None, 100, 30, (8, 16), None) else {
                return;
            };
            std::thread::sleep(Duration::from_millis(1500));
            s.write(b"echo \"first=${PATH%%:*} z=$ZDOTDIR\" rxc-$((6*7))\r".to_vec());
            let t = wait_for(&s, "rxc-42");
            println!("{t}");
            assert!(t.contains("rxc-42"), "screen: {t:?}");
        }

        #[test]
        fn keys_send_xterm_bytes() {
            let m = egui::Modifiers::default();
            let ctrl = egui::Modifiers { ctrl: true, ..m };
            let none = TermMode::empty();
            assert_eq!(key_bytes(egui::Key::Enter, m, none), Some(b"\r".to_vec()));
            assert_eq!(key_bytes(egui::Key::Backspace, m, none), Some(vec![0x7f]));
            assert_eq!(key_bytes(egui::Key::C, ctrl, none), Some(vec![0x03]));
            assert_eq!(key_bytes(egui::Key::D, ctrl, none), Some(vec![0x04]));
            assert_eq!(
                key_bytes(egui::Key::ArrowUp, m, none),
                Some(b"\x1b[A".to_vec())
            );
            assert_eq!(
                key_bytes(egui::Key::ArrowUp, m, TermMode::APP_CURSOR),
                Some(b"\x1bOA".to_vec())
            );
            assert_eq!(
                key_bytes(egui::Key::ArrowLeft, ctrl, none),
                Some(b"\x1b[1;5D".to_vec())
            );
            assert_eq!(key_bytes(egui::Key::A, m, none), None);
            assert_eq!(paste_bytes("a\nb", none), b"a\rb".to_vec());
            assert_eq!(
                paste_bytes("x", TermMode::BRACKETED_PASTE),
                b"\x1b[200~x\x1b[201~".to_vec()
            );
        }

        #[test]
        fn shell_puts_rxcircuit_first() {
            let (_, path) = path_with_exe();
            let first = std::env::split_paths(&path).next();
            assert_eq!(first, rxcircuit_dir());
            // the test program is not called rxcircuit: a script there runs it
            #[cfg(unix)]
            {
                let script = first.unwrap_or_default().join("rxcircuit");
                let text = std::fs::read_to_string(&script).unwrap_or_default();
                let exe = std::env::current_exe().unwrap_or_default();
                assert!(text.contains(&*exe.to_string_lossy()), "{text}");
            }
            let (prog, _, _) = shell_command();
            assert!(!prog.is_empty());
        }
    }
}

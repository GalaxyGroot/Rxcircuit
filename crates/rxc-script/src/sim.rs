// SPDX-License-Identifier: MIT
//! Simulation of the drawing with ngspice, through rSVsim (a separate program): the
//! commands `simulate`, `simplot`, `waves`, `rsvsim` and `simlog`.
//!
//! `simulate` writes the drawing's netlist and runs it: the drawing alone when it holds
//! its sources and analysis as info labels (`spice-1:.tran 1n 1u`), or a test circuit that
//! has a line `.include <drawing>.spc`.
//!
//! rSVsim is looked for in the `simulator` line of `.rxcircuitrc`, then the environment
//! variable `RSVSIM`, then the search path. No Tcl command sets it: a drawing's
//! expressions are Tcl too, and they must not choose a program to start. For the same
//! reason the commands refuse to run while the drawing is being worked on.

use crate::process::{End, Running};
use rxc_engine::{Engine, InstRef};
use rxc_tcl::{Interp, TclError};
use std::cell::{Cell, RefCell};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

/// The startup file's name (in the home folder).
pub const RC_FILE: &str = ".rxcircuitrc";
/// The commands: name, usage, description.
pub const COMMANDS: [(&str, &str, &str); 5] = [
    (
        "simulate",
        "simulate [test.cir] [--vision] [options of rsvsim spice]",
        "Write the drawing's netlist and simulate it with ngspice, through rSVsim. Alone, the \
         drawing holds its sources and analysis as info labels, such as spice-1:.tran 1n 1u. A \
         test circuit loads the netlist, written beside it, with .include <drawing>.spc. \
         --vision opens the waveforms afterwards.",
    ),
    (
        "waves",
        "waves [signal ...]",
        "Open the latest simulation in rSVsim's waveform window, for example: waves v(in) v(out)",
    ),
    (
        "simplot",
        "simplot <signal ...> [-o file.svg|.pdf|.png|.html] [--open]",
        "Plot signals of the latest simulation to a file, for example: \
         simplot v(in) v(out) -o out.png",
    ),
    (
        "simlog",
        "simlog",
        "What the latest simulation printed, and whether it still runs.",
    ),
    (
        "rsvsim",
        "rsvsim <arguments>",
        "Run any rSVsim command, for example: rsvsim help",
    ),
];

/// Most text kept for `simlog`.
const MAX_LOG: usize = 1 << 20;
/// How much of a test circuit is searched for the netlist's name.
const MAX_TEST: u64 = 1 << 20;

/// The user's home folder.
pub fn home() -> Option<PathBuf> {
    let var = |n: &str| {
        std::env::var_os(n)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        var("USERPROFILE").or_else(|| var("HOME"))
    } else {
        var("HOME")
    }
}

/// The path of a `simulator` line, if `line` is one. The rest of the line is the path
/// as it is (backslashes and spaces too); braces or quotes around it are optional.
pub fn simulator_line(line: &str) -> Option<&str> {
    let rest = line.trim().strip_prefix("simulator")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let p = rest.trim();
    let inner = |a: char, b: char| p.strip_prefix(a).and_then(|s| s.strip_suffix(b));
    Some(
        inner('{', '}')
            .or_else(|| inner('"', '"'))
            .unwrap_or(p)
            .trim(),
    )
}

/// The simulator a startup file sets ("": none).
pub fn setting(text: &str) -> String {
    text.lines()
        .filter_map(simulator_line)
        .next_back()
        .unwrap_or_default()
        .to_string()
}

fn exe_name() -> String {
    format!("rsvsim{}", std::env::consts::EXE_SUFFIX)
}

/// The program a user's path means: the file, the file without its `.exe`, or the
/// folder it is in. A relative path is taken from the home folder.
fn resolve(given: &str) -> Option<PathBuf> {
    let base = home().unwrap_or_default();
    let p = match given
        .strip_prefix("~/")
        .or_else(|| given.strip_prefix("~\\"))
    {
        Some(rest) => base.join(rest),
        None => base.join(given),
    };
    if p.is_file() {
        return Some(p);
    }
    let mut named = p.clone().into_os_string();
    named.push(std::env::consts::EXE_SUFFIX);
    [p.join(exe_name()), PathBuf::from(named)]
        .into_iter()
        .find(|p| p.is_file())
}

/// The rsvsim program: `given` (the setting) if it is not empty, else the environment
/// variable `RSVSIM`, else the search path.
pub fn find(given: &str) -> Result<PathBuf, String> {
    let env = std::env::var("RSVSIM").unwrap_or_default();
    for (path, from) in [
        (given, "the simulator setting"),
        (env.trim(), "the environment variable RSVSIM"),
    ] {
        if !path.is_empty() {
            return resolve(path).ok_or_else(|| {
                format!("there is no rsvsim program at \"{path}\" ({from}): {HOW_TO_SET}")
            });
        }
    }
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    // a program opened from the desktop does not get the shell's search path
    if let (true, Some(h)) = (cfg!(unix), home()) {
        dirs.extend([h.join(".local/bin"), h.join(".cargo/bin")]);
        dirs.extend(["/usr/local/bin", "/opt/homebrew/bin"].map(PathBuf::from));
    }
    dirs.iter()
        .filter(|d| d.is_absolute())
        .map(|d| d.join(exe_name()))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("rSVsim, which runs the simulation, was not found: {HOW_TO_SET}"))
}

/// How long a waveform window may take to fail.
const OPENING: Duration = Duration::from_secs(2);

const HOW_TO_SET: &str = "set it in Simulate > Simulator Settings, or put a line \
     \"simulator <path of rsvsim>\" in .rxcircuitrc in your home folder. \
     rSVsim is at https://github.com/GalaxyGroot/rSVsim";

/// One run of rsvsim.
#[derive(Clone, Debug, Default)]
struct Job {
    program: PathBuf,
    args: Vec<String>,
    dir: Option<PathBuf>,
    /// The raw file it makes (`simulate`).
    raw: Option<PathBuf>,
    /// Open the waveforms when it is done.
    waves: bool,
    /// It opens a window, and runs until the user closes that.
    detached: bool,
}

/// What happened in a run in the background since the last [`Sim::poll`].
#[derive(Debug, Default)]
pub struct News {
    pub text: String,
    /// It ended: `Err` with the reason if it failed.
    pub end: Option<End>,
}

/// The simulations of one interpreter.
#[derive(Default)]
pub struct Sim {
    /// The startup file (`None`: no setting is read).
    pub rc: RefCell<Option<PathBuf>>,
    /// Run in the background; the window calls [`Sim::poll`].
    pub background: Cell<bool>,
    /// Where a drawing that was never saved is simulated (`None`: the current folder).
    pub folder: RefCell<Option<PathBuf>>,
    raw: RefCell<Option<PathBuf>>,
    log: RefCell<String>,
    running: RefCell<Option<(Running, Job)>>,
    /// The waveform windows: they do not keep the next simulation waiting.
    windows: RefCell<Vec<Running>>,
}

type Result_<T> = Result<T, String>;

impl Sim {
    /// The program to start.
    pub fn program(&self) -> Result_<PathBuf> {
        find(&self.setting())
    }

    /// The startup file's `simulator` line ("": none).
    pub fn setting(&self) -> String {
        let rc = self.rc.borrow().clone();
        rc.and_then(|p| std::fs::read(p).ok())
            .map(|b| setting(&String::from_utf8_lossy(&b)))
            .unwrap_or_default()
    }

    pub fn is_running(&self) -> bool {
        self.running.borrow().is_some()
    }

    /// Whether a waveform window was opened just now: it may still fail to start.
    pub fn is_opening(&self) -> bool {
        self.windows.borrow().iter().any(|w| w.age() < OPENING)
    }

    /// Open a waveform window. Here (not in the background) a failed start is waited for.
    fn open_window(&self, job: &Job) -> Result_<()> {
        let mut w = begin(job)?;
        while !self.background.get() && w.age() < OPENING {
            if let (text, Some(end)) = w.poll(Duration::from_millis(50)) {
                return end.map_err(|e| window_error(&text, &e));
            }
        }
        self.windows.borrow_mut().push(w);
        Ok(())
    }

    /// Forget the windows that were closed; the errors of those that failed.
    fn check_windows(&self) -> Option<String> {
        let mut errors = Vec::new();
        self.windows.borrow_mut().retain_mut(|w| {
            let (text, end) = w.poll(Duration::ZERO);
            if let Some(Err(e)) = &end {
                errors.push(window_error(&text, e));
            }
            end.is_none()
        });
        (!errors.is_empty()).then(|| errors.join("\n"))
    }

    /// The latest result.
    pub fn result(&self) -> Option<PathBuf> {
        self.raw.borrow().clone()
    }

    /// What the latest run printed.
    pub fn log(&self) -> String {
        self.log.borrow().clone()
    }

    fn note(&self, text: &str) {
        let mut l = self.log.borrow_mut();
        if l.len() < MAX_LOG {
            l.push_str(text);
        }
    }

    /// Stop the run in the background.
    pub fn stop(&self) -> bool {
        match self.running.borrow_mut().take() {
            Some((mut r, _)) => {
                r.stop();
                self.note("stopped\n");
                true
            }
            None => false,
        }
    }

    /// What the run in the background printed and whether it ended.
    pub fn poll(&self) -> News {
        let mut news = self.advance(Duration::ZERO);
        if let Some(e) = self.check_windows() {
            // the simulation's own end is told first
            match &mut news.end {
                Some(Err(first)) => *first = format!("{first}\n{e}"),
                end => *end = Some(Err(e)),
            }
        }
        news
    }

    fn advance(&self, wait: Duration) -> News {
        let mut slot = self.running.borrow_mut();
        let Some((r, job)) = slot.as_mut() else {
            return News::default();
        };
        let (mut text, end) = r.poll(wait);
        let Some(end) = end else {
            self.note(&text);
            return News { text, end: None };
        };
        let job = std::mem::take(job);
        *slot = None;
        let mut end = end.map_err(|e| format!("rsvsim failed: {e}"));
        if let (Ok(()), Some(raw)) = (&end, &job.raw) {
            if raw.is_file() {
                *self.raw.borrow_mut() = Some(raw.clone());
                let next = if self.background.get() && !job.waves {
                    "Simulation done. See it with: waves    or: simplot <signal> ...\n"
                } else {
                    "Simulation done.\n"
                };
                text.push_str(next);
            } else {
                end = Err(format!("rsvsim wrote no {}", raw.display()));
            }
        }
        if let (Ok(()), true, Some(raw)) = (&end, job.waves, &job.raw) {
            let next = Job {
                args: vision(raw, &[]),
                raw: None,
                waves: false,
                detached: true,
                ..job
            };
            end = self.open_window(&next);
        }
        self.note(&text);
        News {
            text,
            end: Some(end),
        }
    }

    /// Run `job`: in the background, or here to its end, printing what it prints.
    fn run(&self, it: &mut Interp, job: Job) -> Result_<()> {
        if job.detached {
            return self.open_window(&job);
        }
        if self.is_running() {
            return Err("a simulation is still running (Simulate > Stop ends it)".into());
        }
        self.log.borrow_mut().clear();
        let r = begin(&job)?;
        *self.running.borrow_mut() = Some((r, job));
        if self.background.get() {
            return Ok(());
        }
        loop {
            let news = self.advance(Duration::from_millis(50));
            if !news.text.is_empty() {
                let words = ["puts", "-nonewline", &news.text].map(str::to_string);
                if let Err(e) = it.call(&words) {
                    self.stop();
                    return Err(e.message());
                }
            }
            if let Some(end) = news.end {
                return end;
            }
        }
    }

    fn simulate(&self, it: &mut Interp, engine: &RefCell<Engine>, a: &[String]) -> Result_<()> {
        if self.is_running() {
            return Err("a simulation is still running (Simulate > Stop ends it)".into());
        }
        let (test, options) = match a.split_first() {
            Some((f, rest)) if !f.starts_with('-') => (Some(absolute(Path::new(f))?), rest),
            _ => (None, a),
        };
        let waves = options.iter().any(|o| o == "--vision");
        let options: Vec<String> = options
            .iter()
            .filter(|o| *o != "--vision")
            .cloned()
            .collect();
        if let Some(t) = test.as_ref().filter(|t| !t.is_file()) {
            return Err(format!("there is no file {}", t.display()));
        }
        // complain before anything is written
        let program = self.program()?;
        let (name, saved, netlist) = netlist(it, engine, true)?;
        let folder = match (test.as_ref().and_then(|t| t.parent()), saved) {
            (Some(d), _) => d.to_path_buf(),
            (None, Some(d)) => d,
            (None, None) => {
                let d = absolute(&self.folder.borrow().clone().unwrap_or_default())?;
                std::fs::create_dir_all(&d)
                    .map_err(|e| format!("cannot make the folder {}: {e}", d.display()))?;
                d
            }
        };
        let file = folder.join(&name);
        let test = test.filter(|t| !same_file(t, &file));
        let netlist = match &test {
            // the test circuit has the `.end`
            Some(_) => self::netlist(it, engine, false)?.2,
            None if has_analysis(&netlist) => netlist,
            None => {
                return Err(format!(
                    "the drawing has no analysis: add an info label such as \
                     spice-1:.tran 1n 1u (Netlist > Make Info Pin), or give a test circuit that \
                     has the line .include {name}: simulate my_test.cir"
                ))
            }
        };
        write_netlist(&file, &netlist)?;
        let mut said = format!("Netlist: {}\n", file.display());
        if let Some(t) = test.as_ref().filter(|t| !mentions(t, &name)) {
            said.push_str(&format!(
                "Note: {} does not mention {name}; to simulate the drawing it needs the line\n  \
                 .include {name}\n",
                t.display()
            ));
        }
        it.call(&["puts", "-nonewline", &said].map(str::to_string))
            .map_err(|e| e.message())?;
        let circuit = test.unwrap_or(file);
        let raw = raw_file(&circuit, &options, &folder);
        // it runs in that folder: short names read better
        let mut args = vec!["spice".to_string(), short(&circuit)];
        if !options.iter().any(|o| is_raw_option(o)) {
            args.extend(["--raw".into(), short(&raw)]);
        }
        args.extend(options);
        // the result of an earlier run must not pass for this one's
        let _ = std::fs::remove_file(&raw);
        self.run(
            it,
            Job {
                program,
                args,
                dir: Some(folder),
                raw: Some(raw),
                waves,
                detached: false,
            },
        )
    }

    /// Run command `name` with the words after it.
    fn command(
        &self,
        it: &mut Interp,
        engine: &RefCell<Engine>,
        name: &str,
        a: &[String],
    ) -> Result_<String> {
        // an expression parameter of the drawing: the engine evaluates it
        if engine.try_borrow_mut().is_err() {
            return Err("not while the drawing is being worked on".into());
        }
        let latest = || {
            self.result()
                .ok_or_else(|| "nothing is simulated yet: use simulate first".to_string())
        };
        let job = |args: Vec<String>, detached: bool| -> Result_<Job> {
            Ok(Job {
                program: self.program()?,
                args,
                detached,
                ..Job::default()
            })
        };
        match name {
            "simlog" => {
                let state = if self.is_running() {
                    "(running)"
                } else {
                    "(ended)"
                };
                return Ok(format!("{}{state}", self.log()));
            }
            "simulate" => self.simulate(it, engine, a)?,
            "simplot" => {
                if a.is_empty() {
                    return Err("usage: simplot <signal ...> [-o file.svg|.pdf|.png|.html]".into());
                }
                let raw = latest()?;
                let mut args = vec!["plot".into(), "--file".into(), raw.to_string_lossy().into()];
                args.extend_from_slice(a);
                let mut j = job(args, false)?;
                j.dir = raw.parent().map(Path::to_path_buf);
                self.run(it, j)?;
            }
            "waves" => {
                let raw = latest()?;
                self.run(it, job(vision(&raw, a), true)?)?;
            }
            _ => {
                let window = a.first().is_some_and(|w| w == "vision")
                    && !a.iter().any(|w| w == "--help" || w == "-h");
                self.run(it, job(a.to_vec(), window)?)?;
            }
        }
        Ok(if self.background.get() && self.is_running() {
            "rSVsim runs in the background; this window stays usable (simlog shows its output)"
                .into()
        } else {
            String::new()
        })
    }
}

fn window_error(printed: &str, end: &str) -> String {
    format!(
        "the waveforms did not open: {}",
        [printed.trim(), end].join(" ").trim()
    )
}

fn begin(job: &Job) -> Result_<Running> {
    Running::start(&job.program, &job.args, job.dir.as_deref(), job.detached)
}

/// `rsvsim vision <raw> --add <signal> ...`
fn vision(raw: &Path, signals: &[String]) -> Vec<String> {
    let mut v = vec!["vision".to_string(), raw.to_string_lossy().into_owned()];
    for s in signals {
        v.extend(["--add".to_string(), s.clone()]);
    }
    v
}

/// A file of the folder rsvsim runs in, by its name (never taken for an option).
fn short(p: &Path) -> String {
    let n = p.file_name().unwrap_or_default().to_string_lossy();
    if n.starts_with('-') {
        format!("./{n}")
    } else {
        n.into_owned()
    }
}

fn absolute(p: &Path) -> Result_<PathBuf> {
    std::env::current_dir()
        .map(|d| d.join(p))
        .map_err(|e| format!("cannot read the current folder: {e}"))
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

fn is_raw_option(o: &str) -> bool {
    o == "-r" || o == "--raw" || o.starts_with("--raw=")
}

/// The raw file the run makes: `--raw`'s, else the circuit's name with `.raw`.
fn raw_file(circuit: &Path, options: &[String], folder: &Path) -> PathBuf {
    for (i, o) in options.iter().enumerate() {
        if let Some(v) = o.strip_prefix("--raw=") {
            return folder.join(v);
        }
        if let (true, Some(v)) = (is_raw_option(o), options.get(i + 1)) {
            return folder.join(v);
        }
    }
    circuit.with_extension("raw")
}

/// The netlist of the current drawing: its file name, the folder of the drawing's file
/// if it was saved, and the text (with or without the final `.end`).
fn netlist(
    it: &mut Interp,
    engine: &RefCell<Engine>,
    end: bool,
) -> Result_<(String, Option<PathBuf>, Vec<u8>)> {
    let mut e = engine
        .try_borrow_mut()
        .map_err(|_| "the drawing is busy".to_string())?;
    if matches!(e.top, InstRef::LibPage(_)) {
        return Err("this is a library page: go to a drawing first".into());
    }
    let mut ev = crate::InterpEval(it);
    let why = |m: String| format!("no netlist could be written: {}", m.trim());
    e.netlist_prepare(true, &mut ev).map_err(why)?;
    let (name, text) = e.netlist_write("spice", "spc", end, &mut ev).map_err(why)?;
    // a drawing's name comes from its file: it must not lead out of the folder
    if name.contains(['/', '\\', ':', '\0']) || name.starts_with('.') {
        return Err(format!(
            "the drawing is named \"{name}\", which cannot be a file name: rename it \
             (page label <name>)"
        ));
    }
    let page = e.doc.page;
    let saved = e
        .doc
        .pages
        .get(page)
        .and_then(|p| p.filename.clone())
        .filter(|f| !f.is_empty());
    let folder = saved.and_then(|f| {
        let p = absolute(Path::new(&f)).ok()?;
        let there = p.is_file() || PathBuf::from(format!("{}.ps", p.display())).is_file();
        there.then(|| p.parent().map(Path::to_path_buf)).flatten()
    });
    Ok((name, folder, text))
}

/// Write the netlist; a file that is not a netlist of XCircuit's or Rxcircuit's stays.
fn write_netlist(file: &Path, text: &[u8]) -> Result_<()> {
    const HEADER: &[u8] = b"*SPICE ";
    if let Ok(f) = std::fs::File::open(file) {
        let mut head = Vec::new();
        let _ = f.take(HEADER.len() as u64).read_to_end(&mut head);
        if !head.is_empty() && head != HEADER {
            return Err(format!(
                "{} was not written by Rxcircuit, so it is not replaced: rename it first",
                file.display()
            ));
        }
    }
    std::fs::write(file, text).map_err(|e| format!("cannot write {}: {e}", file.display()))
}

/// Whether a netlist says what to simulate.
fn has_analysis(netlist: &[u8]) -> bool {
    const WORDS: [&str; 11] = [
        ".tran", ".ac", ".dc", ".op", ".noise", ".tf", ".pz", ".sens", ".disto", ".control", ".sp",
    ];
    String::from_utf8_lossy(netlist).lines().any(|l| {
        let w = l.split_whitespace().next().unwrap_or_default();
        WORDS.iter().any(|x| w.eq_ignore_ascii_case(x))
    })
}

/// Whether the test circuit names the netlist.
fn mentions(test: &Path, name: &str) -> bool {
    let mut b = Vec::new();
    if let Ok(f) = std::fs::File::open(test) {
        let _ = f.take(MAX_TEST).read_to_end(&mut b);
    }
    String::from_utf8_lossy(&b)
        .to_lowercase()
        .contains(&name.to_lowercase())
}

/// Register the commands.
pub(crate) fn install(it: &mut Interp, sim: &Rc<Sim>, engine: &Rc<RefCell<Engine>>) {
    for (name, _, _) in COMMANDS {
        let (sim, engine) = (sim.clone(), engine.clone());
        it.register(
            name,
            Rc::new(move |it: &mut Interp, a: &[String]| {
                sim.command(it, &engine, name, a.get(1..).unwrap_or_default())
                    .map_err(|e| TclError::msg(format!("{name}: {e}")))
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_simulator_line_is_taken_as_it_is() {
        assert_eq!(
            setting("toolbar left\nsimulator C:\\tools\\new\\rsvsim.exe\n"),
            "C:\\tools\\new\\rsvsim.exe"
        );
        assert_eq!(
            setting("simulator {D:/my tools/rsvsim}"),
            "D:/my tools/rsvsim"
        );
        assert_eq!(setting("simulator \"/a b/rsvsim\""), "/a b/rsvsim");
        assert_eq!(setting("  simulator /last\n# simulator /x\n"), "/last");
        assert_eq!(setting("simulator /a\nsimulator\n"), "");
        assert_eq!(setting("simulators /a\n"), "");
        assert_eq!(setting("simulator {"), "{");
    }

    /// `rsvsim vision` runs until its window is closed.
    #[test]
    fn an_open_waveform_window_does_not_block_a_simulation() {
        let (program, args) = if cfg!(windows) {
            ("C:\\Windows\\System32\\ping.exe", ["-n", "30", "127.0.0.1"])
        } else {
            ("/bin/sh", ["-c", "sleep 30", ""])
        };
        let job = |args: &[&str], detached| Job {
            program: program.into(),
            args: args.iter().map(|a| a.to_string()).collect(),
            detached,
            ..Job::default()
        };
        let s = Sim::default();
        s.background.set(true);
        let mut it = Interp::new();
        s.run(&mut it, job(&args, true)).unwrap();
        s.run(&mut it, job(&args, true)).unwrap();
        assert!(!s.is_running() && s.is_opening());
        assert!(s.poll().end.is_none());
        s.run(&mut it, job(&args, false)).unwrap();
        assert!(s.is_running());
        assert!(s.run(&mut it, job(&args, false)).is_err());
        // Stop ends the simulation, not the windows
        assert!(s.stop() && !s.is_running());
        assert_eq!(s.windows.borrow().len(), 2);
        for w in s.windows.borrow_mut().iter_mut() {
            w.stop();
        }
        s.windows.borrow_mut().clear();
        // one that fails is reported
        let bad = if cfg!(windows) {
            ["-zz"]
        } else {
            ["/no/such/script"]
        };
        s.run(&mut it, job(&bad, true)).unwrap();
        let start = std::time::Instant::now();
        let end = loop {
            if let Some(e) = s.poll().end {
                break e;
            }
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(end.unwrap_err().contains("did not open"));
        assert!(s.windows.borrow().is_empty());
    }

    #[test]
    fn a_folder_or_a_name_without_exe_will_do() {
        let d = std::env::temp_dir().join(format!("rxc-sim-find-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join(exe_name());
        std::fs::write(&exe, "").unwrap();
        for given in [exe.clone(), d.clone(), d.join("rsvsim")] {
            let found = find(&given.to_string_lossy()).unwrap();
            assert!(same_file(&found, &exe), "{given:?}: {found:?}");
        }
        let e = find(&d.join("nothing").to_string_lossy()).unwrap_err();
        assert!(
            e.contains("Simulator Settings") && e.contains(".rxcircuitrc"),
            "{e}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_raw_file_follows_the_options() {
        let c = Path::new("/w/a.cir");
        let f = |o: &[&str]| {
            let o: Vec<String> = o.iter().map(|s| s.to_string()).collect();
            raw_file(c, &o, Path::new("/w"))
        };
        assert_eq!(f(&[]), Path::new("/w/a.raw"));
        assert_eq!(f(&["--ascii", "-r", "b.raw"]), Path::new("/w/b.raw"));
        assert_eq!(f(&["--raw=c.raw"]), Path::new("/w/c.raw"));
        assert_eq!(f(&["--raw"]), Path::new("/w/a.raw"));
    }

    #[test]
    fn only_a_netlist_is_replaced() {
        let f = std::env::temp_dir().join(format!("rxc-sim-spc-{}.spc", std::process::id()));
        std::fs::write(&f, "* mine\n").unwrap();
        assert!(write_netlist(&f, b"*SPICE circuit <a>\n").is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "* mine\n");
        std::fs::write(&f, "*SPICE circuit <old>\n").unwrap();
        write_netlist(&f, b"*SPICE circuit <a>\n").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "*SPICE circuit <a>\n");
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn analyses() {
        assert!(has_analysis(b"*x\nR1 a b 1\n .TRAN 1n 1u\n.end"));
        assert!(!has_analysis(b"*x .tran\nR1 a b 1\n.end"));
    }
}

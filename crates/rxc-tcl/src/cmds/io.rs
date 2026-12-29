// SPDX-License-Identifier: MIT
//! Files, channels, `file`, `glob`, `source`, `clock`, `after`, `exit`, `exec`.

use super::{get_index, reg};
use crate::interp::Interp;
use crate::list::{format_list, parse_list};
use crate::value::{get_bool, get_int};
use crate::{wrong_args, TclError, TclResult};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) struct Chan {
    file: std::fs::File,
    rbuf: Vec<u8>,
    rpos: usize,
    eof: bool,
    readable: bool,
    writable: bool,
    binary: bool,
}

pub(crate) struct AfterEvent {
    id: usize,
    due: Option<Instant>,
    script: String,
}

#[derive(Default)]
pub(crate) struct IoState {
    chans: HashMap<String, Chan>,
    next_id: usize,
    events: Vec<AfterEvent>,
    next_after: usize,
}

pub(crate) fn register(it: &mut Interp) {
    reg(it, "puts", cmd_puts);
    reg(it, "gets", cmd_gets);
    reg(it, "read", cmd_read);
    reg(it, "open", cmd_open);
    reg(it, "close", cmd_close);
    reg(it, "eof", cmd_eof);
    reg(it, "flush", cmd_flush);
    reg(it, "seek", cmd_seek);
    reg(it, "tell", cmd_tell);
    reg(it, "fconfigure", cmd_fconfigure);
    reg(it, "fblocked", |_, _| Ok("0".into()));
    reg(it, "fileevent", |_, _| Ok(String::new()));
    reg(it, "chan", cmd_chan);
    reg(it, "file", cmd_file);
    reg(it, "glob", cmd_glob);
    reg(it, "pwd", cmd_pwd);
    reg(it, "cd", cmd_cd);
    reg(it, "source", cmd_source);
    reg(it, "clock", cmd_clock);
    reg(it, "after", cmd_after);
    reg(it, "update", cmd_update);
    reg(it, "vwait", cmd_vwait);
    reg(it, "exit", cmd_exit);
    reg(it, "exec", cmd_exec);
    reg(it, "socket", |_, _| {
        Err(TclError::msg("sockets are disabled"))
    });
    reg(it, "pid", |_, _| Ok(std::process::id().to_string()));
    reg(it, "encoding", cmd_encoding);
}

fn io_err(what: &str, path: &str, e: &std::io::Error) -> TclError {
    let reason = match e.kind() {
        std::io::ErrorKind::NotFound => "no such file or directory".to_string(),
        std::io::ErrorKind::PermissionDenied => "permission denied".to_string(),
        std::io::ErrorKind::AlreadyExists => "file already exists".to_string(),
        _ => e.to_string().to_lowercase(),
    };
    TclError::with_code(format!("{what} \"{path}\": {reason}"), "POSIX")
}

fn no_chan(name: &str) -> TclError {
    TclError::with_code(
        format!("can not find channel named \"{name}\""),
        "TCL LOOKUP CHANNEL",
    )
}

fn cmd_puts(it: &mut Interp, a: &[String]) -> TclResult {
    let usage = "puts ?-nonewline? ?channelId? string";
    let mut args = &a[1..];
    let mut nl = true;
    if args.len() >= 2 && args[0] == "-nonewline" {
        nl = false;
        args = &args[1..];
    }
    let (chan, text) = match args {
        [t] => ("stdout".to_string(), t.clone()),
        [c, t] => (c.clone(), t.clone()),
        [c, t, x] if x == "nonewline" => {
            nl = false;
            (c.clone(), t.clone())
        }
        _ => return Err(wrong_args(usage)),
    };
    let mut s = text;
    if nl {
        s.push('\n');
    }
    match chan.as_str() {
        "stdout" | "stderr" => {
            it.write_out(&chan, &s);
            Ok(String::new())
        }
        "stdin" => Err(TclError::msg("channel \"stdin\" wasn't opened for writing")),
        _ => {
            let c = it.io.chans.get_mut(&chan).ok_or_else(|| no_chan(&chan))?;
            if !c.writable {
                return Err(TclError::msg(format!(
                    "channel \"{chan}\" wasn't opened for writing"
                )));
            }
            let bytes: Vec<u8> = if c.binary {
                s.chars().map(|ch| ch as u32 as u8).collect()
            } else {
                s.into_bytes()
            };
            c.file
                .write_all(&bytes)
                .map_err(|e| TclError::msg(format!("error writing \"{chan}\": {e}")))?;
            Ok(String::new())
        }
    }
}

impl Chan {
    fn fill(&mut self) -> bool {
        if self.rpos > 0 && self.rpos >= self.rbuf.len() {
            self.rbuf.clear();
            self.rpos = 0;
        }
        let mut buf = [0u8; 65536];
        match self.file.read(&mut buf) {
            Ok(0) | Err(_) => false,
            Ok(n) => {
                self.rbuf.extend_from_slice(&buf[..n]);
                true
            }
        }
    }

    fn decode(&self, b: &[u8]) -> String {
        if self.binary {
            b.iter().map(|&x| x as char).collect()
        } else {
            String::from_utf8_lossy(b).into_owned()
        }
    }

    /// One line without its terminator; None at end of file.
    fn gets(&mut self) -> Option<String> {
        loop {
            if let Some(p) = self.rbuf[self.rpos..].iter().position(|&c| c == b'\n') {
                let mut line = &self.rbuf[self.rpos..self.rpos + p];
                if !self.binary && line.last() == Some(&b'\r') {
                    line = &line[..line.len() - 1];
                }
                let s = self.decode(line);
                self.rpos += p + 1;
                return Some(s);
            }
            if self.rbuf.len() - self.rpos > crate::MAX_STRING {
                break;
            }
            if !self.fill() {
                break;
            }
        }
        self.eof = true;
        if self.rpos < self.rbuf.len() {
            let mut line = &self.rbuf[self.rpos..];
            if !self.binary && line.last() == Some(&b'\r') {
                line = &line[..line.len() - 1];
            }
            let s = self.decode(line);
            self.rpos = self.rbuf.len();
            return Some(s);
        }
        None
    }

    fn read_all(&mut self) -> Result<String, TclError> {
        while self.fill() {
            if self.rbuf.len() > crate::MAX_STRING {
                return Err(TclError::msg("file too large"));
            }
        }
        self.eof = true;
        let s = self.decode(&self.rbuf[self.rpos..]);
        self.rpos = self.rbuf.len();
        Ok(if self.binary {
            s
        } else {
            s.replace("\r\n", "\n")
        })
    }
}

fn cmd_gets(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 2 && a.len() != 3 {
        return Err(wrong_args("gets channelId ?varName?"));
    }
    if a[1] == "stdin" {
        let mut line = String::new();
        let n = std::io::stdin().read_line(&mut line).unwrap_or(0);
        let got = n > 0;
        let l = line.trim_end_matches(['\n', '\r']).to_string();
        if let Some(v) = a.get(2) {
            let len = l.chars().count();
            it.set_var2(v, l)?;
            return Ok(if got { len.to_string() } else { "-1".into() });
        }
        return Ok(l);
    }
    let c = it.io.chans.get_mut(&a[1]).ok_or_else(|| no_chan(&a[1]))?;
    if !c.readable {
        return Err(TclError::msg(format!(
            "channel \"{}\" wasn't opened for reading",
            a[1]
        )));
    }
    let line = c.gets();
    match a.get(2) {
        Some(v) => match line {
            Some(l) => {
                let n = l.chars().count();
                it.set_var2(v, l)?;
                Ok(n.to_string())
            }
            None => {
                it.set_var2(v, String::new())?;
                Ok("-1".into())
            }
        },
        None => Ok(line.unwrap_or_default()),
    }
}

fn cmd_read(it: &mut Interp, a: &[String]) -> TclResult {
    let usage = "read channelId ?numChars?\" or \"read ?-nonewline? channelId";
    let (nonl, chan, count) = match &a[1..] {
        [o, c] if o == "-nonewline" => (true, c.clone(), None),
        [c] => (false, c.clone(), None),
        [c, n] => (false, c.clone(), Some(get_int(n)?)),
        _ => return Err(wrong_args(usage)),
    };
    if chan == "stdin" {
        let mut s = String::new();
        let _ = std::io::stdin()
            .take(crate::MAX_STRING as u64)
            .read_to_string(&mut s);
        return Ok(s);
    }
    let c = it.io.chans.get_mut(&chan).ok_or_else(|| no_chan(&chan))?;
    if !c.readable {
        return Err(TclError::msg(format!(
            "channel \"{chan}\" wasn't opened for reading"
        )));
    }
    let mut s = match count {
        None => c.read_all()?,
        Some(n) => {
            let n = n.max(0) as usize;
            let all = c.read_all()?;
            let head: String = all.chars().take(n).collect();
            // push back the rest
            let rest: String = all.chars().skip(n).collect();
            if !rest.is_empty() {
                c.rbuf = if c.binary {
                    rest.chars().map(|x| x as u32 as u8).collect()
                } else {
                    rest.into_bytes()
                };
                c.rpos = 0;
                c.eof = false;
            }
            head
        }
    };
    if nonl && s.ends_with('\n') {
        s.pop();
    }
    Ok(s)
}

fn cmd_open(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 || a.len() > 4 {
        return Err(wrong_args("open fileName ?access? ?permissions?"));
    }
    let name = &a[1];
    if name.starts_with('|') {
        return Err(TclError::msg(
            "exec is disabled: pipelines cannot be opened",
        ));
    }
    let access = a.get(2).cloned().unwrap_or_else(|| "r".into());
    let mut o = std::fs::OpenOptions::new();
    let (mut r, mut w) = (false, false);
    let flags = parse_list(&access)?;
    if flags.len() == 1 && flags[0].chars().all(|c| "rwa+b".contains(c)) && !flags[0].is_empty() {
        let m = flags[0].replace('b', "");
        match m.as_str() {
            "r" => {
                r = true;
                o.read(true);
            }
            "r+" => {
                r = true;
                w = true;
                o.read(true).write(true);
            }
            "w" => {
                w = true;
                o.write(true).create(true).truncate(true);
            }
            "w+" => {
                r = true;
                w = true;
                o.read(true).write(true).create(true).truncate(true);
            }
            "a" => {
                w = true;
                o.append(true).create(true);
            }
            "a+" => {
                r = true;
                w = true;
                o.read(true).append(true).create(true);
            }
            _ => return Err(TclError::msg(format!("illegal access mode \"{access}\""))),
        }
    } else {
        for f in &flags {
            match f.as_str() {
                "RDONLY" => {
                    r = true;
                    o.read(true);
                }
                "WRONLY" => {
                    w = true;
                    o.write(true);
                }
                "RDWR" => {
                    r = true;
                    w = true;
                    o.read(true).write(true);
                }
                "CREAT" => {
                    o.create(true);
                }
                "TRUNC" => {
                    o.truncate(true);
                }
                "APPEND" => {
                    o.append(true);
                }
                "EXCL" => {
                    o.create_new(true);
                }
                "NOCTTY" | "NONBLOCK" | "BINARY" => {}
                other => {
                    return Err(TclError::msg(format!(
                        "invalid access mode \"{other}\": must be APPEND, BINARY, CREAT, EXCL, NOCTTY, NONBLOCK, RDONLY, RDWR, TRUNC, or WRONLY"
                    )))
                }
            }
        }
        if !r && !w {
            r = true;
            o.read(true);
        }
    }
    let file = o
        .open(name)
        .map_err(|e| io_err("couldn't open", name, &e))?;
    it.io.next_id += 1;
    let id = format!("file{}", it.io.next_id + 2);
    it.io.chans.insert(
        id.clone(),
        Chan {
            file,
            rbuf: Vec::new(),
            rpos: 0,
            eof: false,
            readable: r,
            writable: w,
            binary: access.contains('b'),
        },
    );
    Ok(id)
}

fn cmd_close(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 || a.len() > 3 {
        return Err(wrong_args("close channelId ?direction?"));
    }
    if matches!(a[1].as_str(), "stdout" | "stderr" | "stdin") {
        return Ok(String::new());
    }
    match it.io.chans.remove(&a[1]) {
        Some(mut c) => {
            let _ = c.file.flush();
            Ok(String::new())
        }
        None => Err(no_chan(&a[1])),
    }
}

fn cmd_eof(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 2 {
        return Err(wrong_args("eof channelId"));
    }
    if a[1] == "stdin" {
        return Ok("0".into());
    }
    let c = it.io.chans.get(&a[1]).ok_or_else(|| no_chan(&a[1]))?;
    Ok(if c.eof { "1" } else { "0" }.into())
}

fn cmd_flush(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 2 {
        return Err(wrong_args("flush channelId"));
    }
    if matches!(a[1].as_str(), "stdout" | "stderr") {
        return Ok(String::new());
    }
    let c = it.io.chans.get_mut(&a[1]).ok_or_else(|| no_chan(&a[1]))?;
    let _ = c.file.flush();
    Ok(String::new())
}

fn cmd_seek(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 3 && a.len() != 4 {
        return Err(wrong_args("seek channelId offset ?origin?"));
    }
    let off = get_int(&a[2])?;
    let c = it.io.chans.get_mut(&a[1]).ok_or_else(|| no_chan(&a[1]))?;
    let pos = match a.get(3).map(|s| s.as_str()).unwrap_or("start") {
        "start" => SeekFrom::Start(off.max(0) as u64),
        "current" => {
            let unread = (c.rbuf.len() - c.rpos) as i64;
            SeekFrom::Current(off - unread)
        }
        "end" => SeekFrom::End(off),
        o => {
            return Err(TclError::msg(format!(
                "bad origin \"{o}\": must be current, end, or start"
            )))
        }
    };
    c.file
        .seek(pos)
        .map_err(|e| TclError::msg(format!("error during seek on \"{}\": {e}", a[1])))?;
    c.rbuf.clear();
    c.rpos = 0;
    c.eof = false;
    Ok(String::new())
}

fn cmd_tell(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 2 {
        return Err(wrong_args("tell channelId"));
    }
    let c = it.io.chans.get_mut(&a[1]).ok_or_else(|| no_chan(&a[1]))?;
    let p = c.file.stream_position().unwrap_or(0) as i64 - (c.rbuf.len() - c.rpos) as i64;
    Ok(p.to_string())
}

fn cmd_fconfigure(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("fconfigure channelId ?-option value ...?"));
    }
    let name = &a[1];
    let std = matches!(name.as_str(), "stdout" | "stderr" | "stdin");
    if !std && !it.io.chans.contains_key(name) {
        return Err(no_chan(name));
    }
    if a.len() == 2 {
        return Ok("-blocking 1 -buffering full -buffersize 4096 -encoding utf-8 -eofchar {} -translation lf".into());
    }
    if a.len() == 3 {
        return Ok(match a[2].as_str() {
            "-blocking" => "1",
            "-buffering" => "full",
            "-encoding" => "utf-8",
            "-translation" => "lf",
            _ => "",
        }
        .into());
    }
    let mut k = 2;
    while k + 1 < a.len() {
        let v = &a[k + 1];
        if let Some(c) = it.io.chans.get_mut(name) {
            match a[k].as_str() {
                "-translation" => c.binary = v == "binary",
                "-encoding" if v == "binary" => c.binary = true,
                _ => {}
            }
        }
        k += 2;
    }
    Ok(String::new())
}

fn cmd_chan(it: &mut Interp, a: &[String]) -> TclResult {
    const SUBS: &[&str] = &[
        "blocked",
        "close",
        "configure",
        "copy",
        "create",
        "eof",
        "event",
        "flush",
        "gets",
        "names",
        "pending",
        "pipe",
        "pop",
        "postevent",
        "push",
        "puts",
        "read",
        "seek",
        "tell",
        "truncate",
    ];
    if a.len() < 2 {
        return Err(wrong_args("chan subcommand ?arg ...?"));
    }
    let sub = get_index(&a[1], SUBS, "subcommand")?;
    let mut w: Vec<String> = vec![sub.to_string()];
    w.extend_from_slice(&a[2..]);
    match sub {
        "close" => cmd_close(it, &w),
        "configure" => cmd_fconfigure(it, &w),
        "eof" => cmd_eof(it, &w),
        "flush" => cmd_flush(it, &w),
        "gets" => cmd_gets(it, &w),
        "puts" => cmd_puts(it, &w),
        "read" => cmd_read(it, &w),
        "seek" => cmd_seek(it, &w),
        "tell" => cmd_tell(it, &w),
        "blocked" => Ok("0".into()),
        "names" => {
            let mut v: Vec<String> = vec!["stdin".into(), "stdout".into(), "stderr".into()];
            v.extend(it.io.chans.keys().cloned());
            Ok(format_list(&v))
        }
        "pipe" | "create" | "push" | "pop" | "copy" => {
            Err(TclError::msg(format!("chan {sub} is not supported")))
        }
        _ => Ok(String::new()),
    }
}

// ------------------------------------------------------------------- paths

fn is_abs(p: &str) -> bool {
    p.starts_with('/')
        || p.starts_with('~')
        || (cfg!(windows) && (p.starts_with('\\') || p.get(1..2) == Some(":")))
}

fn norm_sep(p: &str) -> String {
    if cfg!(windows) {
        p.replace('\\', "/")
    } else {
        p.to_string()
    }
}

/// The root a path (with `/`) starts at: `/`, or on Windows a drive's `D:/`.
fn root(p: &str) -> Option<&str> {
    let b = p.as_bytes();
    if b.first() == Some(&b'/') {
        p.get(..1)
    } else if cfg!(windows)
        && b.first().is_some_and(u8::is_ascii_alphabetic)
        && b.get(1..3) == Some(b":/")
    {
        p.get(..3)
    } else {
        None
    }
}

pub(crate) fn file_split(p: &str) -> Vec<String> {
    let p = norm_sep(p);
    let mut out = Vec::new();
    let root = root(&p);
    if let Some(r) = root {
        out.push(r.to_string());
    }
    let rest = p.get(root.map_or(0, str::len)..).unwrap_or("");
    for (k, seg) in rest.split('/').filter(|s| !s.is_empty()).enumerate() {
        // a later element starting with ~ is protected with ./
        if seg.starts_with('~') && (k > 0 || root.is_some()) {
            out.push(format!("./{seg}"));
        } else {
            out.push(seg.to_string());
        }
    }
    out
}

pub(crate) fn file_join(parts: &[String]) -> String {
    let mut out = String::new();
    for p in parts {
        let p = norm_sep(p);
        if p.is_empty() {
            continue;
        }
        if is_abs(&p) {
            out = p.trim_end_matches('/').to_string();
            // the root itself keeps its /
            if let Some(r) = root(&p).filter(|r| out.len() < r.len()) {
                out = r.to_string();
            }
            continue;
        }
        let seg = p.trim_end_matches('/');
        let seg = seg
            .strip_prefix("./")
            .filter(|s| s.starts_with('~'))
            .unwrap_or(seg);
        if out.is_empty() {
            out = seg.to_string();
        } else if out.ends_with('/') {
            out.push_str(seg);
        } else {
            out.push('/');
            out.push_str(seg);
        }
    }
    // collapse duplicate separators
    while out.contains("//") {
        out = out.replace("//", "/");
    }
    out
}

fn file_dirname(p: &str) -> String {
    let parts = file_split(p);
    match parts.len() {
        0 => ".".into(),
        1 => {
            if root(&parts[0]).is_some() {
                parts[0].clone()
            } else {
                ".".into()
            }
        }
        n => file_join(&parts[..n - 1]),
    }
}

fn file_tail(p: &str) -> String {
    let parts = file_split(p);
    match parts.last() {
        Some(s) if root(s).is_some() => String::new(),
        Some(s) => s.strip_prefix("./").unwrap_or(s).to_string(),
        None => String::new(),
    }
}

fn split_ext(p: &str) -> (String, String) {
    let sep = |c| c == '/' || (cfg!(windows) && c == '\\');
    let tail_start = p.rfind(sep).map(|i| i + 1).unwrap_or(0);
    let tail = &p[tail_start..];
    match tail.rfind('.') {
        Some(d) => {
            let abs = tail_start + d;
            (p[..abs].to_string(), p[abs..].to_string())
        }
        None => (p.to_string(), String::new()),
    }
}

fn home() -> String {
    let dir = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE"));
    dir.map_or("/".into(), |d| norm_sep(&d))
}

fn expand_tilde(p: &str) -> String {
    if p == "~" {
        return home();
    }
    if let Some(r) = p.strip_prefix("~/") {
        return format!("{}/{r}", home());
    }
    p.to_string()
}

fn normalize(p: &str) -> String {
    let p = expand_tilde(&norm_sep(p));
    let abs = if is_abs(&p) {
        p
    } else {
        let cwd = std::env::current_dir()
            .map(|d| d.display().to_string())
            .unwrap_or_else(|_| "/".into());
        format!("{}/{p}", norm_sep(&cwd))
    };
    let mut stack: Vec<&str> = Vec::new();
    for seg in abs.split('/') {
        match seg {
            "" | "." => {}
            // a drive's own folder has none above it
            ".." if cfg!(windows) && stack.len() == 1 && stack[0].ends_with(':') => {}
            ".." => {
                stack.pop();
            }
            s => stack.push(s),
        }
    }
    let joined = stack.join("/");
    if cfg!(windows) && joined.get(1..) == Some(":") {
        format!("{joined}/")
    } else if cfg!(windows) && joined.get(1..2) == Some(":") {
        joined
    } else {
        format!("/{joined}")
    }
}

fn mtime(m: &std::fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn cmd_file(it: &mut Interp, a: &[String]) -> TclResult {
    const SUBS: &[&str] = &[
        "atime",
        "attributes",
        "channels",
        "copy",
        "delete",
        "dirname",
        "executable",
        "exists",
        "extension",
        "isdirectory",
        "isfile",
        "join",
        "link",
        "lstat",
        "mkdir",
        "mtime",
        "nativename",
        "normalize",
        "owned",
        "pathtype",
        "readable",
        "readlink",
        "rename",
        "rootname",
        "separator",
        "size",
        "split",
        "stat",
        "system",
        "tail",
        "tempfile",
        "type",
        "volumes",
        "writable",
    ];
    if a.len() < 2 {
        return Err(wrong_args("file subcommand ?arg ...?"));
    }
    let sub = get_index(&a[1], SUBS, "subcommand")?;
    let args = &a[2..];
    let one = || -> Result<String, TclError> {
        match args {
            [p] => Ok(expand_tilde(p)),
            _ => Err(wrong_args(&format!("file {sub} name"))),
        }
    };
    let b = |x: bool| -> TclResult { Ok(if x { "1" } else { "0" }.into()) };
    match sub {
        "exists" => b(Path::new(&one()?).exists()),
        "isfile" => b(Path::new(&one()?).is_file()),
        "isdirectory" => b(Path::new(&one()?).is_dir()),
        "readable" => {
            let p = one()?;
            b(std::fs::File::open(&p).is_ok() || Path::new(&p).is_dir())
        }
        "writable" => {
            let p = one()?;
            b(std::fs::metadata(&p)
                .map(|m| !m.permissions().readonly())
                .unwrap_or(false))
        }
        "executable" => {
            let p = one()?;
            b(std::fs::metadata(&p)
                .map(|m| m.is_dir() || exec_bit(&m))
                .unwrap_or(false))
        }
        "owned" => b(Path::new(&one()?).exists()),
        "size" => {
            let p = one()?;
            let m = std::fs::metadata(&p).map_err(|e| io_err("could not read", &p, &e))?;
            Ok(m.len().to_string())
        }
        "mtime" | "atime" => {
            let p = one().or_else(|_| {
                args.first()
                    .cloned()
                    .ok_or_else(|| wrong_args("file mtime name ?time?"))
            })?;
            let m = std::fs::metadata(&p).map_err(|e| io_err("could not read", &p, &e))?;
            Ok(mtime(&m).to_string())
        }
        "type" => {
            let p = one()?;
            let m = std::fs::symlink_metadata(&p).map_err(|e| io_err("could not read", &p, &e))?;
            Ok(if m.file_type().is_symlink() {
                "link"
            } else if m.is_dir() {
                "directory"
            } else {
                "file"
            }
            .into())
        }
        "stat" | "lstat" => {
            let [p, var] = args else {
                return Err(wrong_args(&format!("file {sub} name varName")));
            };
            let m = std::fs::metadata(p).map_err(|e| io_err("could not read", p, &e))?;
            let t = mtime(&m).to_string();
            let ty = if m.is_dir() { "directory" } else { "file" };
            for (k, v) in [
                ("size", m.len().to_string()),
                ("mtime", t.clone()),
                ("atime", t.clone()),
                ("ctime", t),
                ("type", ty.to_string()),
                ("mode", "0".into()),
                ("nlink", "1".into()),
                ("uid", "0".into()),
                ("gid", "0".into()),
                ("ino", "0".into()),
                ("dev", "0".into()),
            ] {
                it.set_var2(&format!("{var}({k})"), v)?;
            }
            Ok(String::new())
        }
        "join" => {
            if args.is_empty() {
                return Err(wrong_args("file join name ?name ...?"));
            }
            Ok(file_join(args))
        }
        "split" => Ok(format_list(&file_split(&one()?))),
        "dirname" => Ok(file_dirname(&one()?)),
        "tail" => Ok(file_tail(&one()?)),
        "rootname" => Ok(split_ext(&one()?).0),
        "extension" => Ok(split_ext(&one()?).1),
        "normalize" => Ok(normalize(&one()?)),
        "nativename" => {
            let p = one()?;
            Ok(if cfg!(windows) {
                p.replace('/', "\\")
            } else {
                p
            })
        }
        "pathtype" => {
            let p = args.first().cloned().unwrap_or_default();
            Ok(if is_abs(&p) { "absolute" } else { "relative" }.into())
        }
        "separator" => Ok(if cfg!(windows) { "\\" } else { "/" }.into()),
        "volumes" => Ok(if cfg!(windows) { "C:/" } else { "/" }.into()),
        "system" => Ok(String::new()),
        "channels" => {
            let mut v: Vec<String> = vec!["stdin".into(), "stdout".into(), "stderr".into()];
            v.extend(it.io.chans.keys().cloned());
            Ok(format_list(&v))
        }
        "attributes" => Ok(String::new()),
        "readlink" => {
            let p = one()?;
            std::fs::read_link(&p)
                .map(|x| x.display().to_string())
                .map_err(|e| io_err("could not read link", &p, &e))
        }
        "mkdir" => {
            for p in args {
                let p = expand_tilde(p);
                std::fs::create_dir_all(&p)
                    .map_err(|e| io_err("can't create directory", &p, &e))?;
            }
            Ok(String::new())
        }
        "delete" => {
            let mut force = false;
            let mut k = 0;
            while k < args.len() && args[k].starts_with('-') {
                match args[k].as_str() {
                    "-force" => force = true,
                    "--" => {
                        k += 1;
                        break;
                    }
                    _ => break,
                }
                k += 1;
            }
            for p in &args[k..] {
                let p = expand_tilde(p);
                let path = Path::new(&p);
                let Ok(m) = std::fs::symlink_metadata(path) else {
                    continue;
                };
                let r = if m.is_dir() {
                    if force {
                        std::fs::remove_dir_all(path)
                    } else {
                        std::fs::remove_dir(path)
                    }
                } else {
                    std::fs::remove_file(path)
                };
                r.map_err(|e| {
                    if m.is_dir() && !force {
                        TclError::msg(format!("error deleting \"{p}\": directory not empty"))
                    } else {
                        io_err("error deleting", &p, &e)
                    }
                })?;
            }
            Ok(String::new())
        }
        "copy" | "rename" => {
            let mut force = false;
            let mut k = 0;
            while k < args.len() && args[k].starts_with('-') {
                match args[k].as_str() {
                    "-force" => force = true,
                    "--" => {
                        k += 1;
                        break;
                    }
                    _ => break,
                }
                k += 1;
            }
            let rest = &args[k..];
            if rest.len() < 2 {
                return Err(wrong_args(&format!(
                    "file {sub} ?-option value ...? source ?source ...? target"
                )));
            }
            let target = expand_tilde(&rest[rest.len() - 1]);
            let tdir = Path::new(&target).is_dir();
            for s in &rest[..rest.len() - 1] {
                let s = expand_tilde(s);
                let dest: PathBuf = if tdir {
                    Path::new(&target).join(file_tail(&s))
                } else {
                    PathBuf::from(&target)
                };
                if dest.exists() && !force {
                    return Err(TclError::msg(format!(
                        "error {}ing \"{s}\" to \"{}\": file already exists",
                        if sub == "copy" { "copy" } else { "renam" },
                        dest.display()
                    )));
                }
                let r = if sub == "copy" {
                    copy_rec(Path::new(&s), &dest)
                } else {
                    std::fs::rename(&s, &dest)
                };
                r.map_err(|e| {
                    io_err(
                        &format!("error {}ing", if sub == "copy" { "copy" } else { "renam" }),
                        &s,
                        &e,
                    )
                })?;
            }
            Ok(String::new())
        }
        "tempfile" => {
            let dir = std::env::temp_dir();
            it.io.next_id += 1;
            let path = dir.join(format!("rxctcl{}_{}", std::process::id(), it.io.next_id));
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(&path)
                .map_err(|e| io_err("couldn't open", &path.display().to_string(), &e))?;
            if let Some(v) = args.first() {
                it.set_var2(v, path.display().to_string())?;
            }
            let id = format!("file{}", it.io.next_id + 2);
            it.io.chans.insert(
                id.clone(),
                Chan {
                    file,
                    rbuf: Vec::new(),
                    rpos: 0,
                    eof: false,
                    readable: true,
                    writable: true,
                    binary: false,
                },
            );
            Ok(id)
        }
        "link" => Err(TclError::msg("file link is not supported")),
        _ => Err(TclError::msg(format!("file {sub} is not supported"))),
    }
}

#[cfg(unix)]
fn exec_bit(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    m.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn exec_bit(_m: &std::fs::Metadata) -> bool {
    true
}

fn copy_rec(src: &Path, dst: &Path) -> std::io::Result<()> {
    if src.is_dir() {
        std::fs::create_dir_all(dst)?;
        for e in std::fs::read_dir(src)? {
            let e = e?;
            copy_rec(&e.path(), &dst.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(src, dst).map(|_| ())
    }
}

/// Expand `{a,b}` alternatives in a glob pattern.
fn brace_expand(p: &str, depth: usize) -> Vec<String> {
    if depth > 20 {
        return vec![p.to_string()];
    }
    let b = p.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' {
            i += 2;
            continue;
        }
        if b[i] == b'{' {
            let mut d = 0;
            let mut j = i;
            let mut commas = vec![];
            while j < b.len() {
                match b[j] {
                    b'\\' => j += 1,
                    b'{' => d += 1,
                    b'}' => {
                        d -= 1;
                        if d == 0 {
                            break;
                        }
                    }
                    b',' if d == 1 => commas.push(j),
                    _ => {}
                }
                j += 1;
            }
            if j >= b.len() {
                return vec![p.to_string()];
            }
            let pre = &p[..i];
            let post = &p[j + 1..];
            let mut alts = Vec::new();
            let mut st = i + 1;
            for c in commas.iter().copied().chain(std::iter::once(j)) {
                alts.push(&p[st..c]);
                st = c + 1;
            }
            let mut out = Vec::new();
            for a in alts {
                for e in brace_expand(&format!("{pre}{a}{post}"), depth + 1) {
                    out.push(e);
                    if out.len() > 10_000 {
                        return out;
                    }
                }
            }
            return out;
        }
        i += 1;
    }
    vec![p.to_string()]
}

fn glob_one(pattern: &str, dir: Option<&str>, types: &[String]) -> Vec<String> {
    let pat = expand_tilde(&norm_sep(pattern));
    let start = root(&pat).unwrap_or("");
    let mut cands = vec![start.to_string()];
    let rest = pat.get(start.len()..).unwrap_or("");
    let segs: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    let base = dir.map(expand_tilde);
    for (k, seg) in segs.iter().enumerate() {
        let last = k + 1 == segs.len();
        let mut next = Vec::new();
        let has_wild = seg.contains(['*', '?', '[', '\\']);
        for c in &cands {
            let real_dir = match (&base, c.is_empty()) {
                (Some(b), true) => b.clone(),
                (Some(b), false) if root(c).is_none() => format!("{b}/{c}"),
                (_, true) => ".".into(),
                _ => c.clone(),
            };
            let join = |name: &str| -> String {
                if c.is_empty() {
                    name.to_string()
                } else if c.ends_with('/') {
                    format!("{c}{name}")
                } else {
                    format!("{c}/{name}")
                }
            };
            if !has_wild {
                let cand = join(seg);
                let real = if c.is_empty() {
                    match &base {
                        Some(b) => format!("{b}/{seg}"),
                        None => seg.to_string(),
                    }
                } else {
                    format!("{real_dir}/{seg}")
                };
                if Path::new(&real).exists() || (!last && Path::new(&real).is_dir()) {
                    next.push(cand);
                }
                continue;
            }
            let Ok(rd) = std::fs::read_dir(&real_dir) else {
                continue;
            };
            let mut names: Vec<String> = rd
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            for n in names {
                if n.starts_with('.') && !seg.starts_with('.') {
                    continue;
                }
                if crate::glob::glob_match(seg, &n, cfg!(windows)) {
                    let cand = join(&n);
                    if !last {
                        let real = format!("{real_dir}/{n}");
                        if !Path::new(&real).is_dir() {
                            continue;
                        }
                    }
                    next.push(cand);
                }
            }
        }
        cands = next;
        if cands.len() > 100_000 {
            break;
        }
    }
    if segs.is_empty() {
        return vec![];
    }
    if !types.is_empty() {
        cands.retain(|c| {
            let real = match &base {
                Some(b) if root(c).is_none() => format!("{b}/{c}"),
                _ => c.clone(),
            };
            let p = Path::new(&real);
            types.iter().any(|t| match t.as_str() {
                "d" => p.is_dir(),
                "f" => p.is_file(),
                "l" => std::fs::symlink_metadata(p)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false),
                _ => true,
            })
        });
    }
    cands
}

fn cmd_glob(_: &mut Interp, a: &[String]) -> TclResult {
    let mut i = 1;
    let mut nocomplain = false;
    let mut dir: Option<String> = None;
    let mut tails = false;
    let mut join = false;
    let mut types: Vec<String> = Vec::new();
    let mut path_prefix: Option<String> = None;
    while i < a.len() && a[i].starts_with('-') {
        let o = get_index(
            &a[i],
            &[
                "--",
                "-directory",
                "-join",
                "-nocomplain",
                "-path",
                "-tails",
                "-types",
            ],
            "option",
        )?;
        match o {
            "--" => {
                i += 1;
                break;
            }
            "-nocomplain" => nocomplain = true,
            "-tails" => tails = true,
            "-join" => join = true,
            "-directory" | "-path" | "-types" => {
                i += 1;
                let v = a
                    .get(i)
                    .cloned()
                    .ok_or_else(|| TclError::msg(format!("missing argument to \"{o}\"")))?;
                match o {
                    "-directory" => dir = Some(v),
                    "-path" => path_prefix = Some(v),
                    _ => types = parse_list(&v)?,
                }
            }
            _ => {}
        }
        i += 1;
    }
    let pats: Vec<String> = if join {
        vec![a[i..].join("/")]
    } else {
        a[i..].to_vec()
    };
    if pats.is_empty() {
        return Err(wrong_args("glob ?switches? name ?name ...?"));
    }
    let mut out = Vec::new();
    for p in &pats {
        let p = match &path_prefix {
            Some(pp) => format!("{pp}{p}"),
            None => p.clone(),
        };
        for e in brace_expand(&p, 0) {
            for m in glob_one(&e, dir.as_deref(), &types) {
                let r = if tails {
                    m
                } else {
                    match &dir {
                        Some(d) if root(&m).is_none() => file_join(&[d.clone(), m]),
                        _ => m,
                    }
                };
                out.push(r);
            }
        }
    }
    if out.is_empty() && !nocomplain {
        let msg = if pats.len() == 1 {
            format!("no files matched glob pattern \"{}\"", pats[0])
        } else {
            format!("no files matched glob patterns \"{}\"", pats.join(" "))
        };
        return Err(TclError::msg(msg));
    }
    Ok(format_list(&out))
}

fn cmd_pwd(_: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 1 {
        return Err(wrong_args("pwd"));
    }
    std::env::current_dir()
        .map(|d| norm_sep(&d.display().to_string()))
        .map_err(|e| TclError::msg(format!("error getting working directory name: {e}")))
}

fn cmd_cd(_: &mut Interp, a: &[String]) -> TclResult {
    if a.len() > 2 {
        return Err(wrong_args("cd ?dirName?"));
    }
    let d = a.get(1).map(|s| expand_tilde(s)).unwrap_or_else(home);
    std::env::set_current_dir(&d)
        .map_err(|e| io_err("couldn't change working directory to", &d, &e))?;
    Ok(String::new())
}

fn cmd_source(it: &mut Interp, a: &[String]) -> TclResult {
    let path = match &a[1..] {
        [p] => p.clone(),
        [e, _enc, p] if e == "-encoding" => p.clone(),
        _ => return Err(wrong_args("source ?-encoding name? fileName")),
    };
    let real = expand_tilde(&path);
    let mut f = std::fs::File::open(&real).map_err(|e| io_err("couldn't read file", &path, &e))?;
    let mut bytes = Vec::new();
    Read::by_ref(&mut f)
        .take(crate::MAX_STRING as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io_err("couldn't read file", &path, &e))?;
    if bytes.len() > crate::MAX_STRING {
        return Err(TclError::msg(format!(
            "couldn't read file \"{path}\": file too large"
        )));
    }
    if let Some(p) = bytes.iter().position(|&b| b == 0x1a) {
        bytes.truncate(p);
    }
    let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
    let saved = std::mem::replace(&mut it.script_file, path.clone());
    let r = it.eval_script(&text);
    it.script_file = saved;
    match r {
        Err(TclError::Return {
            value,
            code,
            level,
            opts,
        }) => {
            if level <= 1 {
                crate::interp::code_to_result(code, value, &opts)
            } else {
                Err(TclError::Return {
                    value,
                    code,
                    level: level - 1,
                    opts,
                })
            }
        }
        Err(e @ TclError::Error { .. }) => Err(it.frame_info(e, &format!("file \"{path}\""))),
        other => other,
    }
}

// ------------------------------------------------------------------- clock

fn now() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

/// Days since 1970-01-01 → (year, month, day).
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn clock_format(secs: i64, fmt: &str) -> String {
    let days = secs.div_euclid(86400);
    let sod = secs.rem_euclid(86400);
    let (y, m, d) = civil(days);
    let (hh, mm, ss) = (sod / 3600, (sod % 3600) / 60, sod % 60);
    let wd = (days + 4).rem_euclid(7) as usize;
    let yday = days - days_from_civil(y, 1, 1) + 1;
    let mi = (m - 1).clamp(0, 11) as usize;
    let mut out = String::new();
    let mut it = fmt.chars();
    while let Some(c) = it.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let Some(f) = it.next() else {
            out.push('%');
            break;
        };
        let h12 = if hh % 12 == 0 { 12 } else { hh % 12 };
        let s = match f {
            'a' => DAYS[wd][..3].to_string(),
            'A' => DAYS[wd].to_string(),
            'b' | 'h' => MONTHS[mi][..3].to_string(),
            'B' => MONTHS[mi].to_string(),
            'c' => clock_format(secs, "%a %b %e %H:%M:%S %Y"),
            'C' => format!("{:02}", y / 100),
            'd' => format!("{d:02}"),
            'D' => format!("{m:02}/{d:02}/{:02}", y % 100),
            'e' => format!("{d:2}"),
            'F' => format!("{y:04}-{m:02}-{d:02}"),
            'H' => format!("{hh:02}"),
            'I' => format!("{h12:02}"),
            'j' => format!("{yday:03}"),
            'k' => format!("{hh:2}"),
            'l' => format!("{h12:2}"),
            'm' => format!("{m:02}"),
            'M' => format!("{mm:02}"),
            'n' => "\n".into(),
            'p' => if hh < 12 { "AM" } else { "PM" }.into(),
            'P' => if hh < 12 { "am" } else { "pm" }.into(),
            'R' => format!("{hh:02}:{mm:02}"),
            's' => secs.to_string(),
            'S' => format!("{ss:02}"),
            't' => "\t".into(),
            'T' => format!("{hh:02}:{mm:02}:{ss:02}"),
            'u' => (if wd == 0 { 7 } else { wd }).to_string(),
            'w' => wd.to_string(),
            'x' => format!("{m:02}/{d:02}/{:02}", y % 100),
            'X' => format!("{hh:02}:{mm:02}:{ss:02}"),
            'y' => format!("{:02}", y % 100),
            'Y' => format!("{y:04}"),
            'z' => "+0000".into(),
            'Z' => "UTC".into(),
            '%' => "%".into(),
            o => format!("%{o}"),
        };
        out.push_str(&s);
    }
    out
}

fn clock_scan(s: &str, fmt: Option<&str>) -> Result<i64, TclError> {
    let bad = || TclError::msg(format!("unable to convert date-time string \"{s}\""));
    if let Some(i) = crate::value::parse_int(s) {
        if fmt.is_none() {
            return Ok(i);
        }
    }
    let fmt = fmt.unwrap_or("%Y-%m-%d %H:%M:%S");
    let (mut y, mut mo, mut d, mut h, mut mi, mut se) = (1970i64, 1i64, 1i64, 0i64, 0i64, 0i64);
    let sc: Vec<char> = s.trim().chars().collect();
    let mut si = 0;
    let mut fi = fmt.chars().peekable();
    let num = |si: &mut usize, max: usize| -> Result<i64, TclError> {
        let st = *si;
        while *si < sc.len() && sc[*si].is_ascii_digit() && *si - st < max {
            *si += 1;
        }
        if *si == st {
            return Err(bad());
        }
        sc[st..*si]
            .iter()
            .collect::<String>()
            .parse()
            .map_err(|_| bad())
    };
    while let Some(c) = fi.next() {
        if c == '%' {
            match fi.next() {
                Some('Y') => y = num(&mut si, 4)?,
                Some('m') => mo = num(&mut si, 2)?,
                Some('d') | Some('e') => d = num(&mut si, 2)?,
                Some('H') => h = num(&mut si, 2)?,
                Some('M') => mi = num(&mut si, 2)?,
                Some('S') => se = num(&mut si, 2)?,
                Some('s') => return num(&mut si, 20),
                _ => return Err(bad()),
            }
        } else if c.is_whitespace() {
            while si < sc.len() && sc[si].is_whitespace() {
                si += 1;
            }
        } else {
            if sc.get(si) != Some(&c) {
                return Err(bad());
            }
            si += 1;
        }
    }
    Ok(days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + se)
}

fn cmd_clock(_: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("clock subcommand ?arg ...?"));
    }
    let sub = get_index(
        &a[1],
        &[
            "add",
            "clicks",
            "format",
            "microseconds",
            "milliseconds",
            "scan",
            "seconds",
        ],
        "subcommand",
    )?;
    let opt = |name: &str| -> Option<String> {
        a.iter()
            .position(|x| x == name)
            .and_then(|p| a.get(p + 1))
            .cloned()
    };
    match sub {
        "seconds" => Ok(now().as_secs().to_string()),
        "milliseconds" => Ok(now().as_millis().to_string()),
        "microseconds" | "clicks" => Ok(now().as_micros().to_string()),
        "format" => {
            let Some(s) = a.get(2) else {
                return Err(wrong_args("clock format clockval ?-format string? ?-gmt boolean? ?-locale LOCALE? ?-timezone ZONE?"));
            };
            let secs = get_int(s)?;
            if let Some(g) = opt("-gmt") {
                get_bool(&g)?;
            }
            let fmt = opt("-format").unwrap_or_else(|| "%a %b %d %H:%M:%S %Z %Y".into());
            Ok(clock_format(secs, &fmt))
        }
        "scan" => {
            let Some(s) = a.get(2) else {
                return Err(wrong_args("clock scan string ?-base seconds? ?-format string? ?-gmt boolean? ?-locale LOCALE? ?-timezone ZONE?"));
            };
            Ok(clock_scan(s, opt("-format").as_deref())?.to_string())
        }
        "add" => {
            let Some(s) = a.get(2) else {
                return Err(wrong_args("clock add clockval ?count unit?..."));
            };
            let mut t = get_int(s)?;
            let mut k = 3;
            while k + 1 < a.len() {
                if a[k].starts_with('-') {
                    k += 2;
                    continue;
                }
                let n = get_int(&a[k])?;
                let unit = a[k + 1].trim_end_matches('s');
                let mul = match unit {
                    "second" => 1,
                    "minute" => 60,
                    "hour" => 3600,
                    "day" => 86400,
                    "week" => 604800,
                    _ => return Err(TclError::msg(format!("unknown unit \"{}\"", a[k + 1]))),
                };
                t = t.wrapping_add(n.wrapping_mul(mul));
                k += 2;
            }
            Ok(t.to_string())
        }
        _ => Ok(String::new()),
    }
}

// --------------------------------------------------------------- events

fn cmd_after(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("after option ?arg ...?"));
    }
    if let Some(ms) = crate::value::parse_int(&a[1]) {
        let ms = ms.max(0) as u64;
        if a.len() == 2 {
            std::thread::sleep(Duration::from_millis(ms));
            return Ok(String::new());
        }
        let script = super::control::concat_args(&a[2..]);
        it.io.next_after += 1;
        let id = it.io.next_after;
        it.io.events.push(AfterEvent {
            id,
            due: Some(Instant::now() + Duration::from_millis(ms)),
            script,
        });
        return Ok(format!("after#{id}"));
    }
    let sub = get_index(&a[1], &["cancel", "idle", "info"], "argument").map_err(|_| {
        TclError::msg(format!(
            "bad argument \"{}\": must be cancel, idle, or info",
            a[1]
        ))
    })?;
    match sub {
        "idle" => {
            if a.len() < 3 {
                return Err(wrong_args("after idle script ?script ...?"));
            }
            let script = super::control::concat_args(&a[2..]);
            it.io.next_after += 1;
            let id = it.io.next_after;
            it.io.events.push(AfterEvent {
                id,
                due: None,
                script,
            });
            Ok(format!("after#{id}"))
        }
        "cancel" => {
            let key = super::control::concat_args(&a[2..]);
            if let Some(n) = key
                .strip_prefix("after#")
                .and_then(|n| n.parse::<usize>().ok())
            {
                it.io.events.retain(|e| e.id != n);
            } else {
                it.io.events.retain(|e| e.script != key);
            }
            Ok(String::new())
        }
        _ => match a.get(2) {
            None => {
                let v: Vec<String> = it
                    .io
                    .events
                    .iter()
                    .map(|e| format!("after#{}", e.id))
                    .collect();
                Ok(format_list(&v))
            }
            Some(id) => {
                let n = id
                    .strip_prefix("after#")
                    .and_then(|n| n.parse::<usize>().ok());
                match it.io.events.iter().find(|e| Some(e.id) == n) {
                    Some(e) => Ok(format_list(&[
                        e.script.clone(),
                        if e.due.is_some() {
                            "timer".into()
                        } else {
                            "idle".into()
                        },
                    ])),
                    None => Err(TclError::msg(format!("event \"{id}\" doesn't exist"))),
                }
            }
        },
    }
}

/// Run idle events and due timers once. Returns whether anything ran.
fn run_events(it: &mut Interp) -> Result<bool, TclError> {
    let now = Instant::now();
    let ready: Vec<AfterEvent> = {
        let (r, keep): (Vec<AfterEvent>, Vec<AfterEvent>) = std::mem::take(&mut it.io.events)
            .into_iter()
            .partition(|e| e.due.is_none_or(|d| d <= now));
        it.io.events = keep;
        r
    };
    let ran = !ready.is_empty();
    for e in ready {
        if let Err(err) = it.eval_global(&e.script) {
            if let TclError::Exit(c) = err {
                return Err(TclError::Exit(c));
            }
            if let TclError::Error { .. } = &err {
                if it.has_command("bgerror") {
                    let _ = it.call(&["bgerror".to_string(), err.message()]);
                } else {
                    let info = err.error_info();
                    it.write_out("stderr", &format!("{info}\n"));
                }
            }
        }
    }
    Ok(ran)
}

fn cmd_update(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() > 2 {
        return Err(wrong_args("update ?idletasks?"));
    }
    for _ in 0..1000 {
        if !run_events(it)? {
            break;
        }
    }
    Ok(String::new())
}

fn cmd_vwait(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 2 {
        return Err(wrong_args("vwait name"));
    }
    let name = a[1].clone();
    let snapshot = |it: &mut Interp| {
        if it.var_exists(&name) {
            it.get_var2(&name).ok()
        } else {
            None
        }
    };
    let before = snapshot(it);
    let start_count = it.cmd_count;
    loop {
        if run_events(it)?
            && (snapshot(it) != before || it.cmd_count != start_count && snapshot(it) != before)
        {
            return Ok(String::new());
        }
        if snapshot(it) != before {
            return Ok(String::new());
        }
        let next = it.io.events.iter().filter_map(|e| e.due).min();
        match next {
            None => {
                if it.io.events.is_empty() {
                    return Err(TclError::msg(format!(
                        "can't wait for variable \"{name}\": would wait forever"
                    )));
                }
            }
            Some(d) => {
                let now = Instant::now();
                if d > now {
                    std::thread::sleep(d - now);
                }
            }
        }
    }
}

fn cmd_exit(_: &mut Interp, a: &[String]) -> TclResult {
    if a.len() > 2 {
        return Err(wrong_args("exit ?returnCode?"));
    }
    let c = match a.get(1) {
        Some(s) => get_int(s)? as i32,
        None => 0,
    };
    Err(TclError::Exit(c))
}

/// The program name as Tcl's exec errors show it: `Tcl_TranslateFileName` collapses
/// repeated `/` separators.
#[cfg(not(target_arch = "wasm32"))]
fn exec_name(p: &str) -> String {
    let mut out = String::with_capacity(p.len());
    for c in p.chars() {
        if c == '/' && out.ends_with('/') {
            continue;
        }
        out.push(c);
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
fn cmd_exec(it: &mut Interp, a: &[String]) -> TclResult {
    if !it.allow_exec {
        // A program path that does not exist fails as in Tcl, so scripts that call a
        // missing tool (pcbout.tcl's QueryLibrary.sh) see the usual error.
        let prog = a.iter().skip(1).find(|w| !w.starts_with('-'));
        if let Some(p) = prog.filter(|p| p.contains('/') && !Path::new(p.as_str()).exists()) {
            return Err(TclError::with_code(
                format!(
                    "couldn't execute \"{}\": no such file or directory",
                    exec_name(p)
                ),
                "POSIX ENOENT {no such file or directory}",
            ));
        }
        return Err(TclError::msg("exec is disabled"));
    }
    let mut args: Vec<String> = a[1..].to_vec();
    let mut keep_nl = false;
    while let Some(f) = args.first() {
        match f.as_str() {
            "-ignorestderr" => {
                args.remove(0);
            }
            "-keepnewline" => {
                keep_nl = true;
                args.remove(0);
            }
            "--" => {
                args.remove(0);
                break;
            }
            _ => break,
        }
    }
    let Some(prog) = args.first() else {
        return Err(wrong_args("exec ?-option ...? arg ?arg ...?"));
    };
    let out = std::process::Command::new(prog)
        .args(&args[1..])
        .output()
        .map_err(|e| {
            TclError::msg(format!(
                "couldn't execute \"{}\": {}",
                exec_name(prog),
                e.to_string().to_lowercase()
            ))
        })?;
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    if !keep_nl && s.ends_with('\n') {
        s.pop();
    }
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        return Err(TclError::with_code(
            if err.is_empty() {
                "child process exited abnormally".to_string()
            } else {
                err
            },
            "CHILDSTATUS",
        ));
    }
    Ok(s)
}

#[cfg(target_arch = "wasm32")]
fn cmd_exec(_: &mut Interp, _: &[String]) -> TclResult {
    Err(TclError::msg("exec is disabled"))
}

fn cmd_encoding(_: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("encoding option ?arg ...?"));
    }
    let sub = get_index(
        &a[1],
        &["convertfrom", "convertto", "dirs", "names", "system"],
        "option",
    )?;
    match sub {
        "system" => Ok("utf-8".into()),
        "names" => Ok("utf-8 iso8859-1 ascii identity".into()),
        "dirs" => Ok(String::new()),
        _ => {
            let (enc, data) = match &a[2..] {
                [d] => ("utf-8".to_string(), d.clone()),
                [e, d] => (e.clone(), d.clone()),
                _ => return Err(wrong_args(&format!("encoding {sub} ?encoding? data"))),
            };
            let utf = enc == "utf-8" || enc == "utf8";
            if sub == "convertto" {
                if utf {
                    Ok(data.as_bytes().iter().map(|&b| b as char).collect())
                } else {
                    Ok(data
                        .chars()
                        .map(|c| if (c as u32) < 256 { c } else { '?' })
                        .collect())
                }
            } else if utf {
                let bytes: Vec<u8> = data.chars().map(|c| c as u32 as u8).collect();
                Ok(String::from_utf8_lossy(&bytes).into_owned())
            } else {
                Ok(data)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths() {
        assert_eq!(file_join(&["a".into(), "b".into()]), "a/b");
        assert_eq!(file_join(&["a".into(), "/b".into()]), "/b");
        assert_eq!(file_dirname("/a/b"), "/a");
        assert_eq!(file_dirname("a"), ".");
        assert_eq!(file_dirname("/a"), "/");
        assert_eq!(file_tail("/a/b/"), "b");
        assert_eq!(split_ext("a/b.c").0, "a/b");
        assert_eq!(split_ext("a.b/c").1, "");
        assert_eq!(
            clock_format(0, "%Y-%m-%d %H:%M:%S %a"),
            "1970-01-01 00:00:00 Thu"
        );
        assert_eq!(clock_format(951782400, "%Y-%m-%d %j"), "2000-02-29 060");
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_is_a_root_on_windows() {
        assert_eq!(file_split(r"D:\a\b.ps"), ["D:/", "a", "b.ps"]);
        assert_eq!(file_dirname("D:/x.ps"), "D:/");
        assert_eq!(file_dirname("D:/"), "D:/");
        assert_eq!(file_dirname("D:/a/x.ps"), "D:/a");
        assert_eq!(file_tail("D:/"), "");
        assert_eq!(file_join(&["D:/".into(), "a".into()]), "D:/a");
        assert_eq!(file_join(&["a".into(), "D:/".into()]), "D:/");
        assert_eq!(normalize("D:/a/.."), "D:/");
        assert_eq!(normalize("D:/../a"), "D:/a");
        assert_eq!(split_ext(r"D:\a.b\c"), (r"D:\a.b\c".into(), String::new()));
        // the drive's own folder, not the current one
        let dir = std::env::current_dir().unwrap().display().to_string();
        let drive = dir.get(..2).unwrap();
        let here = std::fs::read_dir(format!("{drive}/")).unwrap().count();
        let listed = glob_one(&format!("{drive}/*"), None, &[]);
        assert!(!listed.is_empty() && listed.len() <= here);
        for f in &listed {
            assert!(f.starts_with(&format!("{drive}/")), "{f}");
            assert!(std::fs::symlink_metadata(f).is_ok(), "{f}");
        }
    }
}

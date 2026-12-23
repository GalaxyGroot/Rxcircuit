// SPDX-License-Identifier: MIT
//! The interpreter: namespaces, call frames, variables, command dispatch, evaluation.

use crate::list::format_list;
use crate::parse::{parse_script, Command as PCmd, Part, Script};
use crate::value::check_size;
use crate::{CmdFn, TclError, TclResult};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub(crate) type VarRef = Rc<RefCell<Var>>;

/// An insertion-ordered string map (array contents).
#[derive(Default, Clone, Debug)]
pub(crate) struct ArrayMap {
    keys: Vec<String>,
    map: HashMap<String, String>,
}

impl ArrayMap {
    pub fn get(&self, k: &str) -> Option<&String> {
        self.map.get(k)
    }
    pub fn insert(&mut self, k: String, v: String) {
        if !self.map.contains_key(&k) {
            self.keys.push(k.clone());
        }
        self.map.insert(k, v);
    }
    pub fn remove(&mut self, k: &str) -> bool {
        if self.map.remove(k).is_some() {
            self.keys.retain(|x| x != k);
            true
        } else {
            false
        }
    }
    pub fn len(&self) -> usize {
        self.keys.len()
    }
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.keys.iter()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&String, &String)> {
        self.keys
            .iter()
            .filter_map(move |k| self.map.get(k).map(|v| (k, v)))
    }
}

#[derive(Default, Clone, Debug)]
pub(crate) enum VarVal {
    #[default]
    Undef,
    Scalar(String),
    Array(ArrayMap),
}

#[derive(Clone, Debug)]
pub(crate) struct Trace {
    pub ops: Vec<String>,
    pub cmd: String,
    /// added by `trace variable`: the callback gets r/w/u instead of read/write/unset
    pub old: bool,
}

#[derive(Default, Debug)]
pub(crate) struct Var {
    pub val: VarVal,
    pub traces: Vec<Trace>,
    pub in_trace: bool,
}

impl Var {
    pub fn defined(&self) -> bool {
        !matches!(self.val, VarVal::Undef)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Link {
    pub var: VarRef,
    pub elem: Option<String>,
    pub is_link: bool,
}

impl Link {
    fn new() -> Link {
        Link {
            var: Rc::new(RefCell::new(Var::default())),
            elem: None,
            is_link: false,
        }
    }
}

pub(crate) struct Proc {
    pub args: Vec<(String, Option<String>)>,
    pub body: String,
    pub ns: String,
}

#[derive(Clone)]
pub(crate) enum Command {
    Native(CmdFn),
    Proc(Rc<Proc>),
    Alias(Vec<String>),
    Import(String),
}

#[derive(Default)]
pub(crate) struct Namespace {
    pub vars: HashMap<String, Link>,
    pub cmds: HashMap<String, Command>,
    pub exports: Vec<String>,
    pub path: Vec<String>,
    pub children: Vec<String>,
    pub parent: String,
}

pub(crate) struct Frame {
    pub locals: Option<HashMap<String, Link>>,
    pub ns: String,
    pub level: usize,
    pub caller: usize,
    pub words: Vec<String>,
}

/// The `puts` sink for stdout/stderr: `(channel, text)`.
pub type OutputFn = Box<dyn FnMut(&str, &str)>;

/// A Tcl interpreter.
pub struct Interp {
    pub(crate) nss: HashMap<String, Namespace>,
    pub(crate) frames: Vec<Frame>,
    pub(crate) cur: usize,
    depth: usize,
    /// nesting of script evaluations (0 = called by the host at top level)
    active: usize,
    pub(crate) max_depth: usize,
    pub(crate) stack_budget: usize,
    steps: u64,
    step_limit: Option<u64>,
    pub(crate) cmd_count: u64,
    output: OutputFn,
    script_cache: HashMap<String, Rc<Script>>,
    pub(crate) expr_cache: HashMap<String, Rc<crate::expr::Node>>,
    pub(crate) err_line: usize,
    pub(crate) err_reset: bool,
    /// the error's errorInfo was given explicitly (`error msg info`): the failing
    /// command does not add its own "while executing" line
    pub(crate) err_logged: bool,
    pub(crate) script_file: String,
    pub(crate) allow_exec: bool,
    pub(crate) in_unknown: usize,
    pub(crate) io: crate::cmds::io::IoState,
    pub(crate) packages: Vec<(String, String)>,
    pub(crate) pkg_ifneeded: Vec<(String, String, String)>,
    pub(crate) rand_seed: u64,
}

impl Default for Interp {
    fn default() -> Self {
        Interp::new()
    }
}

#[inline(never)]
fn stack_addr() -> usize {
    let x = 0u8;
    std::hint::black_box(&x) as *const u8 as usize
}

thread_local! {
    /// (stack address at the outermost eval, budget in bytes); base 0 = not evaluating
    static STACK: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 1 << 20)) };
}

/// True when nested evaluation/parsing has used more native stack than allowed.
/// Every recursive parser and evaluator checks this, so deep nesting gives an error
/// instead of a stack overflow.
pub(crate) fn stack_exceeded() -> bool {
    STACK.with(|s| {
        let (base, budget) = s.get();
        base != 0 && base.saturating_sub(stack_addr()) > budget
    })
}

/// Normalize a namespace path: collapse runs of colons, make absolute (`::a::b`).
pub(crate) fn norm_ns(s: &str) -> String {
    let parts: Vec<&str> = s
        .split("::")
        .map(|p| p.trim_matches(':'))
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        "::".into()
    } else {
        format!("::{}", parts.join("::"))
    }
}

/// `::a` + `b` → `::a::b`.
pub(crate) fn join_ns(ns: &str, name: &str) -> String {
    if ns == "::" {
        format!("::{name}")
    } else {
        format!("{ns}::{name}")
    }
}

/// Split a qualified name into (namespace part, tail). `a::b::c` → (Some("a::b"), "c").
pub(crate) fn split_qual(name: &str) -> (Option<&str>, &str) {
    match name.rfind("::") {
        Some(p) => {
            let mut ns = &name[..p];
            ns = ns.trim_end_matches(':');
            let tail = &name[p + 2..];
            (Some(ns), tail)
        }
        None => (None, name),
    }
}

/// `a(b)` → ("a", Some("b")).
pub(crate) fn split_array(name: &str) -> (&str, Option<&str>) {
    if name.ends_with(')') {
        if let Some(p) = name.find('(') {
            return (&name[..p], Some(&name[p + 1..name.len() - 1]));
        }
    }
    (name, None)
}

fn truncate_cmd(text: &str) -> String {
    let mut out: String = text.chars().take(150).collect();
    if text.chars().nth(150).is_some() {
        out.push_str("...");
    }
    out
}

const TRANSPARENT: &[&str] = &[
    "if", "while", "for", "foreach", "switch", "catch", "expr", "try", "lmap",
];

impl Interp {
    /// A new interpreter with the core commands. `exec`, pipes and sockets are disabled.
    pub fn new() -> Interp {
        let mut nss = HashMap::new();
        nss.insert("::".to_string(), Namespace::default());
        let mut it = Interp {
            nss,
            frames: vec![Frame {
                locals: None,
                ns: "::".into(),
                level: 0,
                caller: 0,
                words: vec![],
            }],
            cur: 0,
            depth: 0,
            active: 0,
            max_depth: 1000,
            stack_budget: 1 << 20,
            steps: 0,
            step_limit: None,
            cmd_count: 0,
            output: Box::new(|chan, text| {
                use std::io::Write;
                if chan == "stderr" {
                    let mut e = std::io::stderr();
                    let _ = e.write_all(text.as_bytes());
                    let _ = e.flush();
                } else {
                    let mut o = std::io::stdout();
                    let _ = o.write_all(text.as_bytes());
                    let _ = o.flush();
                }
            }),
            script_cache: HashMap::new(),
            expr_cache: HashMap::new(),
            err_line: 1,
            err_reset: false,
            err_logged: false,
            script_file: String::new(),
            allow_exec: false,
            in_unknown: 0,
            io: Default::default(),
            packages: vec![("Tcl".into(), crate::cmds::PATCHLEVEL.into())],
            pkg_ifneeded: Vec::new(),
            rand_seed: 12345,
        };
        crate::cmds::register_all(&mut it);
        it
    }

    /// Evaluate a script at the current level (the global level when called by the host).
    pub fn eval(&mut self, script: &str) -> TclResult {
        let top = self.active == 0;
        if !top {
            return self.eval_script(script);
        }
        self.steps = 0;
        let saved = STACK.with(|s| s.replace((stack_addr(), self.stack_budget)));
        let r = self.eval_script(script);
        STACK.with(|s| s.set(saved));
        self.finish_top(r)
    }

    /// Evaluate at the global level (like `uplevel #0`).
    pub fn eval_global(&mut self, script: &str) -> TclResult {
        let saved = self.cur;
        self.cur = 0;
        let r = self.eval(script);
        self.cur = saved;
        r
    }

    fn finish_top(&mut self, r: TclResult) -> TclResult {
        let r = match r {
            Err(TclError::Return {
                value,
                code,
                level,
                opts,
            }) => {
                if level <= 1 {
                    code_to_result(code, value, &opts)
                } else {
                    Ok(value)
                }
            }
            Err(TclError::Break) => Err(TclError::msg("invoked \"break\" outside of a loop")),
            Err(TclError::Continue) => Err(TclError::msg("invoked \"continue\" outside of a loop")),
            Err(TclError::Other { code, .. }) => {
                Err(TclError::msg(format!("command returned bad code: {code}")))
            }
            other => other,
        };
        if let Err(e @ TclError::Error { .. }) = &r {
            self.record_error(e);
        }
        r
    }

    /// Set `::errorInfo` and `::errorCode` from an error.
    pub(crate) fn record_error(&mut self, e: &TclError) {
        if let TclError::Error { code, .. } = e {
            let info = e.error_info();
            let _ = self.set_global("errorInfo", &info);
            let _ = self.set_global("errorCode", code);
        }
    }

    fn set_global(&mut self, name: &str, value: &str) -> Result<(), TclError> {
        let saved = self.cur;
        self.cur = 0;
        let r = self.set_var2(name, value.to_string());
        self.cur = saved;
        r.map(|_| ())
    }

    /// Register a native command. A qualified name creates its namespaces.
    pub fn register(&mut self, name: &str, f: CmdFn) {
        let full = if name.starts_with("::") {
            name.to_string()
        } else {
            format!("::{name}")
        };
        let (ns, tail) = split_qual(&full);
        let ns = norm_ns(ns.unwrap_or("::"));
        self.ensure_ns(&ns);
        if let Some(n) = self.nss.get_mut(&ns) {
            n.cmds.insert(tail.to_string(), Command::Native(f));
        }
    }

    /// Register a native command from a plain function or closure.
    pub fn register_fn<F>(&mut self, name: &str, f: F)
    where
        F: Fn(&mut Interp, &[String]) -> TclResult + 'static,
    {
        self.register(name, Rc::new(f));
    }

    /// Set a global (or namespace-qualified) variable.
    pub fn set_var(&mut self, name: &str, value: &str) -> Result<(), TclError> {
        self.set_global(name, value)
    }

    /// Read a global (or namespace-qualified) variable without firing traces.
    pub fn get_var(&self, name: &str) -> Option<String> {
        let (base, idx) = split_array(name);
        let (ns, tail) = match split_qual(base) {
            (Some(ns), tail) => (norm_ns(ns), tail),
            (None, tail) => ("::".to_string(), tail),
        };
        let link = self.nss.get(&ns)?.vars.get(tail)?;
        let v = link.var.borrow();
        let elem = match (&link.elem, idx) {
            (Some(e), None) => Some(e.as_str()),
            (None, i) => i,
            (Some(_), Some(_)) => return None,
        };
        match (&v.val, elem) {
            (VarVal::Scalar(s), None) => Some(s.clone()),
            (VarVal::Array(m), Some(e)) => m.get(e).cloned(),
            _ => None,
        }
    }

    /// Unset a global variable; returns whether it existed.
    pub fn unset_var(&mut self, name: &str) -> bool {
        let saved = self.cur;
        self.cur = 0;
        let r = self.unset_var2(name, true).is_ok();
        self.cur = saved;
        r
    }

    /// Where `puts` to stdout/stderr goes: `(channel, text)`; text includes the newline.
    pub fn set_output(&mut self, w: OutputFn) {
        self.output = w;
    }

    /// Enable or disable `exec` and `open |pipeline` (disabled by default).
    pub fn allow_exec(&mut self, on: bool) {
        self.allow_exec = on;
    }

    /// Limit the number of commands one top-level `eval` may execute (None: unlimited).
    pub fn set_step_limit(&mut self, limit: Option<u64>) {
        self.step_limit = limit;
    }

    /// Maximum nesting depth of evaluations (default 1000).
    pub fn set_recursion_limit(&mut self, n: usize) {
        self.max_depth = n.max(1);
    }

    /// Maximum native stack, in bytes, nested evaluation may use (default 1 MiB).
    /// Raise it only when the interpreter runs on a thread with a larger stack.
    pub fn set_stack_budget(&mut self, bytes: usize) {
        self.stack_budget = bytes;
    }

    /// Does a command with this name exist (resolved from the global namespace)?
    /// Remove a native command and hand it over, so a wrapper registered under its name
    /// is the only way to reach it.
    pub fn take_native(&mut self, name: &str) -> Option<CmdFn> {
        let full = format!("::{}", name.trim_start_matches("::"));
        let (ns, tail) = split_qual(&full);
        let ns = norm_ns(ns.unwrap_or("::"));
        let cmds = &mut self.nss.get_mut(&ns)?.cmds;
        if !matches!(cmds.get(tail), Some(Command::Native(_))) {
            return None;
        }
        match cmds.remove(tail) {
            Some(Command::Native(f)) => Some(f),
            _ => None,
        }
    }

    pub fn has_command(&self, name: &str) -> bool {
        self.resolve_cmd(name).is_some()
    }

    /// Invoke a command with already-substituted words.
    pub fn call(&mut self, words: &[String]) -> TclResult {
        let top = self.active == 0;
        if !top {
            return self.invoke(words);
        }
        self.steps = 0;
        let saved = STACK.with(|s| s.replace((stack_addr(), self.stack_budget)));
        let r = self.invoke(words);
        STACK.with(|s| s.set(saved));
        self.finish_top(r)
    }

    pub(crate) fn write_out(&mut self, chan: &str, text: &str) {
        (self.output)(chan, text);
    }

    // ----------------------------------------------------------------- namespaces

    pub(crate) fn cur_ns(&self) -> String {
        self.frames
            .get(self.cur)
            .map(|f| f.ns.clone())
            .unwrap_or_else(|| "::".into())
    }

    pub(crate) fn ensure_ns(&mut self, full: &str) {
        if self.nss.contains_key(full) {
            return;
        }
        let (parent, _) = split_qual(full);
        let parent = norm_ns(parent.unwrap_or("::"));
        if parent != full {
            self.ensure_ns(&parent);
        }
        let ns = Namespace {
            parent: parent.clone(),
            ..Default::default()
        };
        self.nss.insert(full.to_string(), ns);
        if let Some(p) = self.nss.get_mut(&parent) {
            if !p.children.iter().any(|c| c == full) && parent != full {
                p.children.push(full.to_string());
            }
        }
    }

    /// Resolve a namespace name relative to the current namespace.
    pub(crate) fn resolve_ns_name(&self, name: &str) -> Option<String> {
        if name.starts_with("::") {
            let n = norm_ns(name);
            return self.nss.contains_key(&n).then_some(n);
        }
        let cur = self.cur_ns();
        let a = norm_ns(&join_ns(&cur, name));
        if self.nss.contains_key(&a) {
            return Some(a);
        }
        let g = norm_ns(name);
        if self.nss.contains_key(&g) {
            return Some(g);
        }
        None
    }

    /// The absolute name a relative namespace name would get when created.
    pub(crate) fn abs_ns_name(&self, name: &str) -> String {
        if name.starts_with("::") {
            norm_ns(name)
        } else {
            norm_ns(&join_ns(&self.cur_ns(), name))
        }
    }

    pub(crate) fn delete_ns(&mut self, full: &str) {
        let children = self
            .nss
            .get(full)
            .map(|n| n.children.clone())
            .unwrap_or_default();
        for c in children {
            self.delete_ns(&c);
        }
        if let Some(ns) = self.nss.remove(full) {
            if let Some(p) = self.nss.get_mut(&ns.parent) {
                p.children.retain(|c| c != full);
            }
        }
    }

    // ------------------------------------------------------------------ commands

    fn lookup_in(&self, ns: &str, tail: &str) -> Option<(String, Command)> {
        let c = self.nss.get(ns)?.cmds.get(tail)?;
        Some((join_ns(ns, tail), c.clone()))
    }

    /// Find a command; returns its fully qualified name and definition.
    pub(crate) fn resolve_cmd(&self, name: &str) -> Option<(String, Command)> {
        let found = self.resolve_cmd_raw(name)?;
        // follow imports
        let mut cur = found;
        for _ in 0..16 {
            match &cur.1 {
                Command::Import(target) => {
                    let (ns, tail) = split_qual(target);
                    let ns = norm_ns(ns.unwrap_or("::"));
                    cur = self.lookup_in(&ns, tail)?;
                }
                _ => return Some(cur),
            }
        }
        None
    }

    pub(crate) fn resolve_cmd_raw(&self, name: &str) -> Option<(String, Command)> {
        let (q, tail) = split_qual(name);
        if tail.is_empty() {
            return None;
        }
        match q {
            Some(q) => {
                if name.starts_with("::") {
                    self.lookup_in(&norm_ns(q), tail)
                } else {
                    let cur = self.cur_ns();
                    self.lookup_in(&norm_ns(&join_ns(&cur, q)), tail)
                        .or_else(|| self.lookup_in(&norm_ns(q), tail))
                }
            }
            None => {
                let cur = self.cur_ns();
                if let Some(c) = self.lookup_in(&cur, tail) {
                    return Some(c);
                }
                if let Some(ns) = self.nss.get(&cur) {
                    for p in &ns.path {
                        if let Some(c) = self.lookup_in(p, tail) {
                            return Some(c);
                        }
                    }
                }
                self.lookup_in("::", tail)
            }
        }
    }

    /// Where a new command called `name` goes: (namespace, tail).
    pub(crate) fn cmd_target(&self, name: &str) -> Result<(String, String), TclError> {
        let (q, tail) = split_qual(name);
        let ns = match q {
            Some(q) => {
                let full = if name.starts_with("::") {
                    norm_ns(q)
                } else {
                    self.abs_ns_name(q)
                };
                if !self.nss.contains_key(&full) {
                    return Err(TclError::msg(format!(
                        "can't create procedure \"{name}\": unknown namespace"
                    )));
                }
                full
            }
            None => self.cur_ns(),
        };
        Ok((ns, tail.to_string()))
    }

    pub(crate) fn define_cmd(&mut self, name: &str, cmd: Command) -> Result<(), TclError> {
        let (ns, tail) = self.cmd_target(name)?;
        if let Some(n) = self.nss.get_mut(&ns) {
            n.cmds.insert(tail, cmd);
        }
        self.script_cache_clear_if_big();
        Ok(())
    }

    /// Remove a command by its (possibly relative) name; returns false if missing.
    pub(crate) fn delete_cmd(&mut self, name: &str) -> bool {
        if let Some((full, _)) = self.resolve_cmd_raw(name) {
            let (ns, tail) = split_qual(&full);
            let ns = norm_ns(ns.unwrap_or("::"));
            if let Some(n) = self.nss.get_mut(&ns) {
                return n.cmds.remove(tail).is_some();
            }
        }
        false
    }

    fn script_cache_clear_if_big(&mut self) {
        if self.script_cache.len() > 4000 {
            self.script_cache.clear();
        }
    }

    fn step(&mut self) -> Result<(), TclError> {
        self.cmd_count += 1;
        self.limit_tick()
    }

    /// Count work against the step limit (commands and script evaluations).
    pub(crate) fn limit_tick(&mut self) -> Result<(), TclError> {
        self.steps += 1;
        if let Some(l) = self.step_limit {
            if self.steps > l {
                return Err(TclError::with_code(
                    "command count limit exceeded",
                    "TCL LIMIT COMMANDS",
                ));
            }
        }
        Ok(())
    }

    /// Invoke a command with substituted words.
    pub(crate) fn invoke(&mut self, words: &[String]) -> TclResult {
        self.step()?;
        let Some(name) = words.first() else {
            return Ok(String::new());
        };
        match self.resolve_cmd(name) {
            Some((_, cmd)) => self.call_cmd(cmd, words),
            None => {
                if self.in_unknown < 20 {
                    if let Some((_, unk)) = self.resolve_cmd("unknown") {
                        let mut w = Vec::with_capacity(words.len() + 1);
                        w.push("unknown".to_string());
                        w.extend_from_slice(words);
                        self.in_unknown += 1;
                        let r = self.call_cmd(unk, &w);
                        self.in_unknown -= 1;
                        return r;
                    }
                }
                Err(TclError::with_code(
                    format!("invalid command name \"{name}\""),
                    format!("TCL LOOKUP COMMAND {}", crate::list::quote_element(name)),
                ))
            }
        }
    }

    pub(crate) fn call_proc_direct(&mut self, cmd: Command, words: &[String]) -> TclResult {
        self.call_cmd(cmd, words)
    }

    fn call_cmd(&mut self, cmd: Command, words: &[String]) -> TclResult {
        match cmd {
            Command::Native(f) => f(self, words),
            Command::Proc(p) => self.call_proc(&p, words),
            Command::Alias(prefix) => {
                let mut w = prefix;
                w.extend_from_slice(words.get(1..).unwrap_or(&[]));
                self.enter()?;
                let r = self.invoke(&w);
                self.depth -= 1;
                r
            }
            Command::Import(_) => Err(TclError::msg("bad import")),
        }
    }

    pub(crate) fn push_frame(
        &mut self,
        locals: Option<HashMap<String, Link>>,
        ns: String,
        words: Vec<String>,
    ) -> usize {
        let caller = self.cur;
        let level = self.frames.get(caller).map(|f| f.level + 1).unwrap_or(1);
        self.frames.push(Frame {
            locals,
            ns,
            level,
            caller,
            words,
        });
        let saved = self.cur;
        self.cur = self.frames.len() - 1;
        saved
    }

    pub(crate) fn pop_frame(&mut self, saved: usize) {
        let idx = self.cur;
        self.frames.truncate(idx.max(1));
        self.cur = saved;
    }

    fn call_proc(&mut self, p: &Rc<Proc>, words: &[String]) -> TclResult {
        let name = words.first().cloned().unwrap_or_default();
        let args = words.get(1..).unwrap_or(&[]);
        let np = p.args.len();
        let has_args = np > 0 && p.args[np - 1].0 == "args";
        let usage = || {
            let mut u = name.clone();
            for (k, (a, d)) in p.args.iter().enumerate() {
                if has_args && k == np - 1 {
                    u.push_str(" ?arg ...?");
                } else if d.is_some() {
                    u.push_str(&format!(" ?{a}?"));
                } else {
                    u.push(' ');
                    u.push_str(a);
                }
            }
            TclError::with_code(format!("wrong # args: should be \"{u}\""), "TCL WRONGARGS")
        };
        let mut locals: HashMap<String, Link> = HashMap::new();
        for (k, (a, d)) in p.args.iter().enumerate() {
            let v = if has_args && k == np - 1 {
                format_list(args.get(k..).unwrap_or(&[]))
            } else if let Some(v) = args.get(k) {
                v.clone()
            } else if let Some(d) = d {
                d.clone()
            } else {
                return Err(usage());
            };
            let l = Link::new();
            l.var.borrow_mut().val = VarVal::Scalar(v);
            locals.insert(a.clone(), l);
        }
        if !has_args && args.len() > np {
            return Err(usage());
        }
        self.enter()?;
        let saved = self.push_frame(Some(locals), p.ns.clone(), words.to_vec());
        let r = self.eval_script(&p.body);
        self.pop_frame(saved);
        self.depth -= 1;
        match r {
            Ok(v) => Ok(v),
            Err(TclError::Return {
                value,
                code,
                level,
                opts,
            }) => {
                if level <= 1 {
                    code_to_result(code, value, &opts)
                } else {
                    Err(TclError::Return {
                        value,
                        code,
                        level: level - 1,
                        opts,
                    })
                }
            }
            Err(TclError::Break) => Err(self.frame_info(
                TclError::msg("invoked \"break\" outside of a loop"),
                &format!("procedure \"{name}\""),
            )),
            Err(TclError::Continue) => Err(self.frame_info(
                TclError::msg("invoked \"continue\" outside of a loop"),
                &format!("procedure \"{name}\""),
            )),
            Err(e @ TclError::Error { .. }) => {
                Err(self.frame_info(e, &format!("procedure \"{name}\"")))
            }
            Err(e) => Err(e),
        }
    }

    /// Append `\n    (<what> line N)` to an error's errorInfo (at a script boundary).
    pub(crate) fn frame_info(&mut self, e: TclError, what: &str) -> TclError {
        match e {
            TclError::Error {
                msg,
                mut info,
                code,
            } => {
                if info.is_empty() {
                    info = msg.clone();
                }
                info.push_str(&format!("\n    ({what} line {})", self.err_line));
                self.err_reset = true;
                TclError::Error { msg, info, code }
            }
            other => other,
        }
    }

    // ----------------------------------------------------------------- evaluation

    pub(crate) fn enter(&mut self) -> Result<(), TclError> {
        self.depth += 1;
        if self.depth > self.max_depth || stack_exceeded() {
            self.depth -= 1;
            return Err(TclError::with_code(
                "too many nested evaluations (infinite loop?)",
                "TCL LIMIT STACK",
            ));
        }
        Ok(())
    }

    pub(crate) fn parse_cached(&mut self, s: &str) -> Result<Rc<Script>, TclError> {
        if let Some(sc) = self.script_cache.get(s) {
            return Ok(sc.clone());
        }
        let sc = Rc::new(parse_script(s)?);
        if s.len() < 200_000 {
            self.script_cache_clear_if_big();
            self.script_cache.insert(s.to_string(), sc.clone());
        }
        Ok(sc)
    }

    /// Evaluate a script in the current frame (no top-level conversion of codes).
    pub(crate) fn eval_script(&mut self, s: &str) -> TclResult {
        let sc = match self.parse_cached(s) {
            Ok(sc) => sc,
            Err(e) => {
                self.err_line = 1;
                self.err_reset = false;
                return Err(e);
            }
        };
        self.eval_parsed(&sc)
    }

    pub(crate) fn eval_parsed(&mut self, sc: &Script) -> TclResult {
        self.limit_tick()?;
        if stack_exceeded() {
            return Err(TclError::with_code(
                "too many nested evaluations (infinite loop?)",
                "TCL LIMIT STACK",
            ));
        }
        self.active += 1;
        let r = self.run_cmds(sc);
        self.active -= 1;
        r
    }

    fn run_cmds(&mut self, sc: &Script) -> TclResult {
        let mut result = String::new();
        for c in &sc.cmds {
            match self.eval_cmd(c) {
                Ok(r) => result = r,
                Err((
                    TclError::Error {
                        msg,
                        mut info,
                        code,
                    },
                    from_subst,
                )) => {
                    let text = sc.cmd_text(c);
                    let transparent = from_subst
                        || matches!(c.words.first().and_then(|w| w.parts.first()),
                            Some(Part::Lit(n)) if c.words.first().map(|w| w.parts.len()) == Some(1)
                                && TRANSPARENT.contains(&n.as_str()));
                    if self.err_logged {
                        self.err_logged = false;
                        self.err_line = c.line;
                        self.err_reset = false;
                    } else if info.is_empty() {
                        info = format!("{msg}\n    while executing\n\"{}\"", truncate_cmd(text));
                        self.err_line = c.line;
                        self.err_reset = false;
                    } else if transparent && !self.err_reset {
                        self.err_line = c.line + self.err_line.saturating_sub(1);
                    } else {
                        info.push_str(&format!(
                            "\n    invoked from within\n\"{}\"",
                            truncate_cmd(text)
                        ));
                        self.err_line = c.line;
                        self.err_reset = false;
                    }
                    return Err(TclError::Error { msg, info, code });
                }
                Err((e, _)) => return Err(e),
            }
        }
        Ok(result)
    }

    /// Substitute and invoke one command. The flag says the error came from a
    /// substitution rather than from the command itself.
    fn eval_cmd(&mut self, c: &PCmd) -> Result<String, (TclError, bool)> {
        let mut words: Vec<String> = Vec::with_capacity(c.words.len());
        for w in &c.words {
            let v = self.subst_parts(&w.parts).map_err(|e| {
                let has_cmd = w.parts.iter().any(|p| matches!(p, Part::Cmd(_)));
                let sub = has_cmd && matches!(&e, TclError::Error { info, .. } if !info.is_empty());
                (e, sub)
            })?;
            if w.expand {
                let items = crate::list::parse_list(&v).map_err(|e| (e, false))?;
                words.extend(items);
            } else {
                words.push(v);
            }
        }
        if words.is_empty() {
            return Ok(String::new());
        }
        self.invoke(&words).map_err(|e| (e, false))
    }

    pub(crate) fn subst_parts(&mut self, parts: &[Part]) -> TclResult {
        if let [Part::Lit(s)] = parts {
            return Ok(s.clone());
        }
        let mut out = String::new();
        for p in parts {
            match p {
                Part::Lit(s) => out.push_str(s),
                Part::Var(name, idx) => {
                    let v = match idx {
                        None => self.get_var2(name)?,
                        Some(ip) => {
                            let i = self.subst_parts(ip)?;
                            self.get_elem(name, &i)?
                        }
                    };
                    out.push_str(&v);
                }
                Part::Cmd(sc) => {
                    let v = self.eval_parsed(sc)?;
                    out.push_str(&v);
                }
            }
            check_size(out.len())?;
        }
        Ok(out)
    }

    // ------------------------------------------------------------------ variables

    /// Find (or create) the variable table entry for an unindexed name.
    /// Err(reason) when a qualified name's namespace does not exist.
    pub(crate) fn find_link(
        &mut self,
        base: &str,
        create: bool,
    ) -> Result<Option<Link>, &'static str> {
        if base.contains("::") {
            let (q, tail) = split_qual(base);
            let q = q.unwrap_or("");
            let ns = if base.starts_with("::") {
                let n = norm_ns(q);
                self.nss.contains_key(&n).then_some(n)
            } else {
                self.resolve_ns_name(q)
            };
            let Some(ns) = ns else {
                return if create {
                    Err("parent namespace doesn't exist")
                } else {
                    Ok(None)
                };
            };
            if tail.is_empty() {
                return Ok(None);
            }
            let n = match self.nss.get_mut(&ns) {
                Some(n) => n,
                None => return Ok(None),
            };
            if let Some(l) = n.vars.get(tail) {
                return Ok(Some(l.clone()));
            }
            if create {
                let l = Link::new();
                n.vars.insert(tail.to_string(), l.clone());
                return Ok(Some(l));
            }
            return Ok(None);
        }
        let cur = self.cur;
        let Some(frame) = self.frames.get_mut(cur) else {
            return Ok(None);
        };
        if let Some(locals) = frame.locals.as_mut() {
            if let Some(l) = locals.get(base) {
                return Ok(Some(l.clone()));
            }
            if create {
                let l = Link::new();
                locals.insert(base.to_string(), l.clone());
                return Ok(Some(l));
            }
            return Ok(None);
        }
        let ns = frame.ns.clone();
        if let Some(l) = self.nss.get(&ns).and_then(|n| n.vars.get(base)) {
            return Ok(Some(l.clone()));
        }
        if ns != "::" {
            if let Some(l) = self.nss.get("::").and_then(|n| n.vars.get(base)) {
                if l.var.borrow().defined() {
                    return Ok(Some(l.clone()));
                }
            }
        }
        if create {
            let l = Link::new();
            if let Some(n) = self.nss.get_mut(&ns) {
                n.vars.insert(base.to_string(), l.clone());
            }
            return Ok(Some(l));
        }
        Ok(None)
    }

    fn fire_traces(
        &mut self,
        var: &VarRef,
        n1: &str,
        n2: Option<&str>,
        op: &str,
    ) -> Result<(), TclError> {
        let traces: Vec<Trace> = {
            let v = var.borrow();
            if v.in_trace || v.traces.is_empty() {
                return Ok(());
            }
            v.traces
                .iter()
                .filter(|t| t.ops.iter().any(|o| o == op))
                .cloned()
                .collect()
        };
        if traces.is_empty() {
            return Ok(());
        }
        var.borrow_mut().in_trace = true;
        let mut res = Ok(());
        for t in traces.iter().rev() {
            let opname = if t.old { op.get(..1).unwrap_or(op) } else { op };
            let script = format!("{} {}", t.cmd, format_list(&[n1, n2.unwrap_or(""), opname]));
            if let Err(e) = self.eval_script(&script) {
                res = Err(e);
                break;
            }
        }
        var.borrow_mut().in_trace = false;
        match res {
            Err(TclError::Error { msg, .. }) => Err(TclError::msg(msg)),
            Err(TclError::Return { value, .. }) => Err(TclError::msg(value)),
            Err(e) => Err(e),
            Ok(()) => Ok(()),
        }
    }

    /// Read a variable (`name` may be `a(b)`), firing read traces.
    pub(crate) fn get_var2(&mut self, name: &str) -> TclResult {
        let (base, idx) = split_array(name);
        match idx {
            Some(i) => {
                let (b, i) = (base.to_string(), i.to_string());
                self.get_elem_named(&b, &i, name)
            }
            None => self.get_scalar(name, name),
        }
    }

    pub(crate) fn get_elem(&mut self, base: &str, idx: &str) -> TclResult {
        let full = format!("{base}({idx})");
        self.get_elem_named(base, idx, &full)
    }

    fn get_scalar(&mut self, base: &str, shown: &str) -> TclResult {
        let cant = |why: &str| {
            TclError::with_code(format!("can't read \"{shown}\": {why}"), "TCL READ VARNAME")
        };
        let link = self
            .find_link(base, false)
            .ok()
            .flatten()
            .ok_or_else(|| cant("no such variable"))?;
        if let Some(e) = &link.elem {
            let e = e.clone();
            return self.read_elem(&link.var, base, &e, shown);
        }
        self.fire_traces(&link.var, base, None, "read")
            .map_err(|e| cant(&e.message()))?;
        let v = link.var.borrow();
        match &v.val {
            VarVal::Scalar(s) => Ok(s.clone()),
            VarVal::Array(_) => Err(cant("variable is array")),
            VarVal::Undef => Err(cant("no such variable")),
        }
    }

    fn get_elem_named(&mut self, base: &str, idx: &str, shown: &str) -> TclResult {
        let cant = |why: &str| {
            TclError::with_code(format!("can't read \"{shown}\": {why}"), "TCL READ VARNAME")
        };
        let link = self
            .find_link(base, false)
            .ok()
            .flatten()
            .ok_or_else(|| cant("no such variable"))?;
        if link.elem.is_some() {
            return Err(cant("variable isn't array"));
        }
        self.read_elem(&link.var, base, idx, shown)
    }

    fn read_elem(&mut self, var: &VarRef, base: &str, idx: &str, shown: &str) -> TclResult {
        let cant = |why: &str| {
            TclError::with_code(format!("can't read \"{shown}\": {why}"), "TCL READ VARNAME")
        };
        self.fire_traces(var, base, Some(idx), "read")
            .map_err(|e| cant(&e.message()))?;
        let v = var.borrow();
        match &v.val {
            VarVal::Array(m) => m
                .get(idx)
                .cloned()
                .ok_or_else(|| cant("no such element in array")),
            VarVal::Scalar(_) => Err(cant("variable isn't array")),
            VarVal::Undef => Err(cant("no such variable")),
        }
    }

    /// Set a variable (`name` may be `a(b)`), firing write traces. Returns the new value.
    pub(crate) fn set_var2(&mut self, name: &str, value: String) -> TclResult {
        check_size(value.len())?;
        let (base, idx) = split_array(name);
        let cant = |why: &str| {
            TclError::with_code(format!("can't set \"{name}\": {why}"), "TCL WRITE VARNAME")
        };
        let link = match self.find_link(base, true) {
            Ok(Some(l)) => l,
            Ok(None) => return Err(cant("no such variable")),
            Err(why) => return Err(cant(why)),
        };
        let elem: Option<String> = match (&link.elem, idx) {
            (Some(e), None) => Some(e.clone()),
            (None, i) => i.map(|s| s.to_string()),
            (Some(_), Some(_)) => return Err(cant("variable isn't array")),
        };
        {
            let mut v = link.var.borrow_mut();
            match &elem {
                None => match &v.val {
                    VarVal::Array(_) => return Err(cant("variable is array")),
                    _ => v.val = VarVal::Scalar(value.clone()),
                },
                Some(e) => match &mut v.val {
                    VarVal::Scalar(_) => return Err(cant("variable isn't array")),
                    VarVal::Undef => {
                        let mut m = ArrayMap::default();
                        m.insert(e.clone(), value.clone());
                        v.val = VarVal::Array(m);
                    }
                    VarVal::Array(m) => {
                        m.insert(e.clone(), value.clone());
                        if m.len() > 10_000_000 {
                            return Err(TclError::msg("array size limit exceeded"));
                        }
                    }
                },
            }
            if v.traces.is_empty() {
                return Ok(value);
            }
        }
        let tbase = base.to_string();
        self.fire_traces(&link.var, &tbase, elem.as_deref(), "write")
            .map_err(|e| cant(&e.message()))?;
        let v = link.var.borrow();
        Ok(match (&v.val, &elem) {
            (VarVal::Scalar(s), None) => s.clone(),
            (VarVal::Array(m), Some(e)) => m.get(e).cloned().unwrap_or(value),
            _ => value,
        })
    }

    /// Unset a variable or array element.
    pub(crate) fn unset_var2(&mut self, name: &str, complain: bool) -> Result<(), TclError> {
        let (base, idx) = split_array(name);
        let cant = |why: &str| {
            TclError::with_code(
                format!("can't unset \"{name}\": {why}"),
                "TCL UNSET VARNAME",
            )
        };
        let link = match self.find_link(base, false) {
            Ok(Some(l)) => l,
            _ => {
                return if complain {
                    Err(cant("no such variable"))
                } else {
                    Ok(())
                };
            }
        };
        let elem: Option<String> = match (&link.elem, idx) {
            (Some(e), None) => Some(e.clone()),
            (None, i) => i.map(|s| s.to_string()),
            (Some(_), Some(_)) => {
                return if complain {
                    Err(cant("variable isn't array"))
                } else {
                    Ok(())
                }
            }
        };
        let fire;
        {
            let mut v = link.var.borrow_mut();
            match &elem {
                None => {
                    if !v.defined() {
                        return if complain {
                            Err(cant("no such variable"))
                        } else {
                            Ok(())
                        };
                    }
                    v.val = VarVal::Undef;
                    fire = !v.traces.is_empty();
                }
                Some(e) => {
                    match &mut v.val {
                        VarVal::Array(m) => {
                            if !m.remove(e) {
                                return if complain {
                                    Err(cant("no such element in array"))
                                } else {
                                    Ok(())
                                };
                            }
                        }
                        VarVal::Scalar(_) => {
                            return if complain {
                                Err(cant("variable isn't array"))
                            } else {
                                Ok(())
                            };
                        }
                        VarVal::Undef => {
                            return if complain {
                                Err(cant("no such variable"))
                            } else {
                                Ok(())
                            };
                        }
                    }
                    fire = !v.traces.is_empty();
                }
            }
        }
        if fire {
            let _ = self.fire_traces(&link.var, base, elem.as_deref(), "unset");
            if elem.is_none() {
                link.var.borrow_mut().traces.clear();
            }
        }
        // a plain local or namespace variable leaves its table
        if elem.is_none() && !link.is_link {
            self.remove_entry(base, &link);
        }
        Ok(())
    }

    fn remove_entry(&mut self, base: &str, link: &Link) {
        // only remove when no other link shares the variable
        if Rc::strong_count(&link.var) > 2 {
            return;
        }
        if base.contains("::") {
            return;
        }
        let cur = self.cur;
        if let Some(f) = self.frames.get_mut(cur) {
            if let Some(l) = f.locals.as_mut() {
                l.remove(base);
                return;
            }
            let ns = f.ns.clone();
            if let Some(n) = self.nss.get_mut(&ns) {
                if n.vars
                    .get(base)
                    .is_some_and(|l| Rc::ptr_eq(&l.var, &link.var))
                {
                    n.vars.remove(base);
                }
            }
        }
    }

    /// Does the variable (or element) exist?
    pub(crate) fn var_exists(&mut self, name: &str) -> bool {
        let (base, idx) = split_array(name);
        let Ok(Some(link)) = self.find_link(base, false) else {
            return false;
        };
        let v = link.var.borrow();
        let elem = match (&link.elem, idx) {
            (Some(e), None) => Some(e.as_str()),
            (None, i) => i,
            _ => return false,
        };
        match (&v.val, elem) {
            (VarVal::Scalar(_), None) | (VarVal::Array(_), None) => true,
            (VarVal::Array(m), Some(e)) => m.get(e).is_some(),
            _ => false,
        }
    }

    /// Get the variable behind a name for array operations: (var, displayed base).
    pub(crate) fn array_var(
        &mut self,
        name: &str,
        create: bool,
    ) -> Result<Option<VarRef>, TclError> {
        match self.find_link(name, create) {
            Ok(Some(l)) => {
                if l.elem.is_some() {
                    return Ok(None);
                }
                Ok(Some(l.var))
            }
            Ok(None) => Ok(None),
            Err(why) => Err(TclError::msg(format!("can't set \"{name}\": {why}"))),
        }
    }

    /// Link `local` in the current frame to `other` as seen from frame `target`.
    pub(crate) fn link_var(
        &mut self,
        target: usize,
        other: &str,
        local: &str,
    ) -> Result<(), TclError> {
        let saved = self.cur;
        self.cur = target;
        let (base, idx) = split_array(other);
        let r = self.find_link(base, true);
        self.cur = saved;
        let link = match r {
            Ok(Some(l)) => l,
            Ok(None) => return Err(TclError::msg(format!("can't upvar to \"{other}\""))),
            Err(why) => {
                return Err(TclError::msg(format!(
                    "can't upvar from \"{other}\": {why}"
                )))
            }
        };
        let link = match (link.elem.clone(), idx) {
            (None, Some(i)) => Link {
                var: link.var,
                elem: Some(i.to_string()),
                is_link: true,
            },
            (e, None) => Link {
                var: link.var,
                elem: e,
                is_link: true,
            },
            (Some(_), Some(_)) => {
                return Err(TclError::msg(format!(
                    "can't upvar to \"{other}\": variable isn't array"
                )))
            }
        };
        if split_array(local).1.is_some() {
            return Err(TclError::msg(format!(
                "bad variable name \"{local}\": can't create a scalar variable that looks like an array element"
            )));
        }
        let table: &mut HashMap<String, Link> = if local.contains("::") {
            let (q, tail) = split_qual(local);
            let ns = self.resolve_ns_name(q.unwrap_or("::"));
            let Some(ns) = ns else {
                return Err(TclError::msg(format!(
                    "can't upvar to \"{local}\": parent namespace doesn't exist"
                )));
            };
            let Some(n) = self.nss.get_mut(&ns) else {
                return Ok(());
            };
            return insert_link(&mut n.vars, tail, link);
        } else {
            let cur = self.cur;
            let Some(f) = self.frames.get_mut(cur) else {
                return Ok(());
            };
            match f.locals.as_mut() {
                Some(l) => l,
                None => {
                    let ns = f.ns.clone();
                    match self.nss.get_mut(&ns) {
                        Some(n) => &mut n.vars,
                        None => return Ok(()),
                    }
                }
            }
        };
        insert_link(table, local, link)
    }

    /// Resolve an uplevel/upvar level spec to a frame index. Returns (frame, consumed).
    pub(crate) fn level_frame(&self, spec: &str) -> Option<usize> {
        let cur_level = self.frames.get(self.cur)?.level;
        let target = if let Some(abs) = spec.strip_prefix('#') {
            let n: i64 = crate::value::parse_int(abs)?;
            if n < 0 {
                return None;
            }
            n as usize
        } else {
            if !spec.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                return None;
            }
            let n = crate::value::parse_int(spec)?;
            if n < 0 || n as usize > cur_level {
                return None;
            }
            cur_level - n as usize
        };
        if target > cur_level {
            return None;
        }
        let mut i = self.cur;
        for _ in 0..100_000 {
            let f = self.frames.get(i)?;
            if f.level <= target {
                return Some(i);
            }
            i = f.caller;
        }
        None
    }

    /// Names of the visible variables in the current frame.
    pub(crate) fn frame_var_names(&self, locals_only: bool) -> Vec<String> {
        let Some(f) = self.frames.get(self.cur) else {
            return vec![];
        };
        let defined = |l: &Link| l.elem.is_some() || l.var.borrow().defined();
        match &f.locals {
            Some(l) => {
                let mut v: Vec<String> = l
                    .iter()
                    .filter(|(_, x)| defined(x) && !(locals_only && x.is_link))
                    .map(|(k, _)| k.clone())
                    .collect();
                v.sort();
                v
            }
            None => {
                let mut v: Vec<String> = self
                    .nss
                    .get(&f.ns)
                    .map(|n| {
                        n.vars
                            .iter()
                            .filter(|(_, x)| defined(x))
                            .map(|(k, _)| k.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                v.sort();
                v
            }
        }
    }

    pub(crate) fn ns_var_names(&self, ns: &str) -> Vec<String> {
        let mut v: Vec<String> = self
            .nss
            .get(ns)
            .map(|n| {
                n.vars
                    .iter()
                    .filter(|(_, x)| x.elem.is_some() || x.var.borrow().defined())
                    .map(|(k, _)| k.clone())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    /// Add a variable trace.
    pub(crate) fn add_trace(
        &mut self,
        name: &str,
        ops: Vec<String>,
        cmd: String,
        old: bool,
    ) -> Result<(), TclError> {
        let (base, _) = split_array(name);
        let link = match self.find_link(base, true) {
            Ok(Some(l)) => l,
            _ => {
                return Err(TclError::msg(format!(
                    "can't trace \"{name}\": parent namespace doesn't exist"
                )))
            }
        };
        link.var.borrow_mut().traces.push(Trace { ops, cmd, old });
        Ok(())
    }

    pub(crate) fn remove_trace(&mut self, name: &str, ops: &[String], cmd: &str) {
        let (base, _) = split_array(name);
        if let Ok(Some(link)) = self.find_link(base, false) {
            let mut v = link.var.borrow_mut();
            if let Some(p) = v.traces.iter().position(|t| t.cmd == cmd && t.ops == ops) {
                v.traces.remove(p);
            }
        }
    }

    pub(crate) fn trace_info(&mut self, name: &str) -> Vec<(Vec<String>, String)> {
        let (base, _) = split_array(name);
        match self.find_link(base, false) {
            Ok(Some(link)) => link
                .var
                .borrow()
                .traces
                .iter()
                .rev()
                .map(|t| (t.ops.clone(), t.cmd.clone()))
                .collect(),
            _ => vec![],
        }
    }
}

fn insert_link(table: &mut HashMap<String, Link>, local: &str, link: Link) -> Result<(), TclError> {
    if let Some(ex) = table.get(local) {
        if Rc::ptr_eq(&ex.var, &link.var) && ex.elem == link.elem && !ex.is_link {
            return Err(TclError::msg("can't upvar from variable to itself"));
        }
        if !ex.is_link && ex.var.borrow().defined() {
            return Err(TclError::msg(format!(
                "variable \"{local}\" already exists"
            )));
        }
    }
    table.insert(local.to_string(), link);
    Ok(())
}

/// Turn a `return -code` into the result of a proc call (or the top level).
pub(crate) fn code_to_result(code: i32, value: String, opts: &[(String, String)]) -> TclResult {
    let opt = |k: &str| opts.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone());
    match code {
        0 => Ok(value),
        1 => Err(TclError::Error {
            msg: value,
            info: opt("-errorinfo").unwrap_or_default(),
            code: opt("-errorcode").unwrap_or_else(|| "NONE".into()),
        }),
        2 => Err(TclError::Return {
            value,
            code: 0,
            level: 1,
            opts: vec![],
        }),
        3 => Err(TclError::Break),
        4 => Err(TclError::Continue),
        c => Err(TclError::Other { code: c, value }),
    }
}

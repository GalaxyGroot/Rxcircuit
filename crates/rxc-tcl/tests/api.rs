// SPDX-License-Identifier: MIT
//! The public API and the safety limits.

use rxc_tcl::{format_list, parse_list, Interp, TclError};
use std::cell::RefCell;
use std::rc::Rc;

#[test]
fn register_and_call_native() {
    let mut it = Interp::new();
    it.register(
        "xcircuit::page",
        Rc::new(|_it: &mut Interp, a: &[String]| Ok(format!("page:{}", a[1..].join(",")))),
    );
    assert_eq!(
        it.eval("xcircuit::page load x.ps").ok().as_deref(),
        Some("page:load,x.ps")
    );
    assert_eq!(
        it.eval("namespace exists xcircuit").ok().as_deref(),
        Some("1")
    );
    assert_eq!(
        it.eval("namespace eval xcircuit { page a }")
            .ok()
            .as_deref(),
        Some("page:a")
    );
    // args[0] is the name as invoked
    it.register(
        "echo0",
        Rc::new(|_it: &mut Interp, a: &[String]| Ok(a[0].clone())),
    );
    assert_eq!(it.eval("::echo0").ok().as_deref(), Some("::echo0"));
}

#[test]
fn native_errors_propagate() {
    let mut it = Interp::new();
    it.register(
        "fail",
        Rc::new(|_it: &mut Interp, _a: &[String]| Err(TclError::msg("nope"))),
    );
    let e = it.eval("set x [fail]").err();
    assert_eq!(e.as_ref().map(|e| e.message()), Some("nope".to_string()));
    assert_eq!(
        it.get_var("errorInfo").as_deref(),
        Some("nope\n    while executing\n\"fail\"")
    );
    assert_eq!(it.eval("catch fail m; set m").ok().as_deref(), Some("nope"));
}

#[test]
fn native_can_eval() {
    let mut it = Interp::new();
    it.register(
        "twice",
        Rc::new(|it: &mut Interp, a: &[String]| {
            let s = a.get(1).cloned().unwrap_or_default();
            it.eval(&s)?;
            it.eval(&s)
        }),
    );
    assert_eq!(
        it.eval("set n 0; twice {incr n}").ok().as_deref(),
        Some("2")
    );
}

#[test]
fn vars_api() {
    let mut it = Interp::new();
    assert!(it.set_var("a", "1").is_ok());
    assert!(it.set_var("arr(k)", "v").is_ok());
    assert!(it.set_var("ns::x", "1").is_err());
    it.eval("namespace eval ns {}").ok();
    assert!(it.set_var("ns::x", "5").is_ok());
    assert_eq!(it.get_var("a").as_deref(), Some("1"));
    assert_eq!(it.get_var("arr(k)").as_deref(), Some("v"));
    assert_eq!(it.get_var("::ns::x").as_deref(), Some("5"));
    assert_eq!(it.get_var("nothere"), None);
    assert_eq!(it.eval("set a").ok().as_deref(), Some("1"));
    assert!(it.unset_var("a"));
    assert_eq!(it.get_var("a"), None);
}

#[test]
fn output_capture() {
    let log = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
    let l2 = log.clone();
    let mut it = Interp::new();
    it.set_output(Box::new(move |c, t| {
        l2.borrow_mut().push((c.to_string(), t.to_string()))
    }));
    it.eval("puts hi; puts -nonewline stderr err; puts stdout {a b}")
        .ok();
    assert_eq!(
        *log.borrow(),
        vec![
            ("stdout".to_string(), "hi\n".to_string()),
            ("stderr".to_string(), "err".to_string()),
            ("stdout".to_string(), "a b\n".to_string())
        ]
    );
}

#[test]
fn exit_is_visible() {
    let mut it = Interp::new();
    assert_eq!(it.eval("catch {exit 3}"), Err(TclError::Exit(3)));
    assert_eq!(it.eval("exit"), Err(TclError::Exit(0)));
}

#[test]
fn top_level_codes() {
    let mut it = Interp::new();
    assert_eq!(it.eval("return abc").ok().as_deref(), Some("abc"));
    assert_eq!(
        it.eval("break").map_err(|e| e.message()),
        Err("invoked \"break\" outside of a loop".into())
    );
    assert_eq!(
        it.eval("return -code error boom").map_err(|e| e.message()),
        Err("boom".into())
    );
}

#[test]
fn recursion_limit() {
    let mut it = Interp::new();
    let r = it.eval("proc r {n} { r [incr n] }; r 0");
    assert_eq!(
        r.map_err(|e| e.message()),
        Err("too many nested evaluations (infinite loop?)".into())
    );
    // the interpreter is still usable afterwards
    assert_eq!(it.eval("expr 1+1").ok().as_deref(), Some("2"));
    // a moderately deep legitimate recursion works
    // (debug builds use about 25 KB of native stack per level, release about 5 KB)
    let depth = if cfg!(debug_assertions) { 25 } else { 100 };
    let r = it.eval(&format!("proc d {{n}} {{ if {{$n == 0}} {{return 0}}; expr {{1 + [d [expr {{$n-1}}]]}} }}; d {depth}"));
    assert_eq!(r.ok(), Some(depth.to_string()));
    it.set_recursion_limit(20);
    assert!(it.eval("d 25").is_err());
    assert_eq!(it.eval("d 3").ok().as_deref(), Some("3"));
}

#[test]
fn deep_recursion_with_big_stack() {
    // a host that runs the interpreter on a big stack can raise the budget
    let r = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(|| {
            let mut it = Interp::new();
            it.set_stack_budget(200 << 20);
            let a = it.eval(
                "proc d {n} { if {$n == 0} {return 0}; expr {1 + [d [expr {$n-1}]]} }; d 900",
            );
            let b = it.eval("proc r {n} { r [incr n] }; catch {r 0} m; set m");
            (a.ok(), b.ok())
        })
        .map(|h| h.join().ok());
    let (a, b) = r.ok().flatten().unwrap_or((None, None));
    assert_eq!(a.as_deref(), Some("900"));
    assert_eq!(
        b.as_deref(),
        Some("too many nested evaluations (infinite loop?)")
    );
}

#[test]
fn deeply_nested_brackets_and_exprs() {
    let mut it = Interp::new();
    let s = format!("{}1{}", "[set x ".repeat(5000), "]".repeat(5000));
    assert!(it.eval(&s).is_err());
    let e = format!("expr {{{}1{}}}", "(".repeat(5000), ")".repeat(5000));
    assert!(it.eval(&e).is_err());
    let r = format!("regexp {{{}a{}}} a", "(".repeat(5000), ")".repeat(5000));
    assert!(it.eval(&r).is_err());
    assert_eq!(it.eval("expr {((((1))))+1}").ok().as_deref(), Some("2"));
}

#[test]
fn step_limit() {
    let mut it = Interp::new();
    it.set_step_limit(Some(10_000));
    let r = it.eval("while 1 {}");
    assert!(r.is_err());
    // the limit is per top-level eval
    assert_eq!(it.eval("set x 1").ok().as_deref(), Some("1"));
}

#[test]
fn size_limits() {
    let mut it = Interp::new();
    assert!(it.eval("string repeat x 100000000").is_err());
    assert!(it.eval("lrepeat 100000000 abc").is_err());
    assert!(it.eval("format %200000000s x").is_err());
    assert!(it
        .eval("set s [string repeat x 1000000]; while 1 { append s $s }")
        .is_err());
    assert_eq!(
        it.eval("string length [string repeat ab 1000]")
            .ok()
            .as_deref(),
        Some("2000")
    );
}

#[test]
fn exec_disabled_by_default() {
    let mut it = Interp::new();
    assert_eq!(
        it.eval("exec ls").map_err(|e| e.message()),
        Err("exec is disabled".into())
    );
    assert!(it.eval("open |ls").is_err());
    assert!(it.eval("socket localhost 80").is_err());
    // a program path that does not exist gives Tcl's message
    assert_eq!(
        it.eval("exec /nonexistent/tool.sh a b")
            .map_err(|e| e.message()),
        Err("couldn't execute \"/nonexistent/tool.sh\": no such file or directory".into())
    );
    assert_eq!(
        it.get_var("errorCode").as_deref(),
        Some("POSIX ENOENT {no such file or directory}")
    );
    // repeated separators are shown collapsed, as Tcl_TranslateFileName does
    assert_eq!(
        it.eval("exec /nonexistent//dir///tool.sh")
            .map_err(|e| e.message()),
        Err("couldn't execute \"/nonexistent/dir/tool.sh\": no such file or directory".into())
    );
}

#[test]
fn default_unknown_handler() {
    let mut it = Interp::new();
    assert_eq!(
        it.eval("nosuch 1 2").map_err(|e| e.message()),
        Err("invalid command name \"nosuch\"".into())
    );
    assert_eq!(
        it.get_var("errorCode").as_deref(),
        Some("TCL LOOKUP COMMAND nosuch")
    );
    // xcircuit.tcl renames it and chains to it
    let r = it.eval(
        "rename unknown tcl_unknown
         proc unknown args {
             if {[lindex $args 0] eq {hello}} { return world }
             return [uplevel 1 [list tcl_unknown {*}$args]]
         }
         list [hello] [catch {nosuch} m] $m",
    );
    assert_eq!(
        r.map_err(|e| e.message()),
        Ok("world 1 {invalid command name \"nosuch\"}".into())
    );
}

#[test]
fn list_helpers() {
    assert_eq!(
        format_list(&["a", "b c", "", "{", "x\"y", "#z"]),
        "a {b c} {} \\{ x\\\"y #z"
    );
    assert_eq!(format_list(&["#z"]), "{#z}");
    assert_eq!(
        parse_list("a {b c} \"d e\" f\\ g").ok(),
        Some(vec![
            "a".to_string(),
            "b c".into(),
            "d e".into(),
            "f g".into()
        ])
    );
    assert!(parse_list("{a").is_err());
    let items = vec![
        "a b".to_string(),
        "{".into(),
        "}".into(),
        "\\".into(),
        "$x".into(),
        "[y]".into(),
        "\n".into(),
    ];
    let s = format_list(&items);
    assert_eq!(parse_list(&s).ok(), Some(items));
}

#[test]
fn error_messages() {
    let mut it = Interp::new();
    let m = |it: &mut Interp, s: &str| it.eval(s).err().map(|e| e.message()).unwrap_or_default();
    assert_eq!(m(&mut it, "foo"), "invalid command name \"foo\"");
    assert_eq!(m(&mut it, "set x"), "can't read \"x\": no such variable");
    assert_eq!(
        m(&mut it, "set"),
        "wrong # args: should be \"set varName ?newValue?\""
    );
    assert_eq!(m(&mut it, "incr abc x"), "expected integer but got \"x\"");
    assert_eq!(it.get_var("errorCode").as_deref(), Some("TCL VALUE NUMBER"));
}

#[test]
fn error_info_and_line() {
    let mut it = Interp::new();
    let r = it.eval("proc p {} {\n  set a 1\n  error boom\n}\ncatch p m o\ndict get $o -errorinfo");
    assert_eq!(
        r.ok().as_deref(),
        Some("boom\n    while executing\n\"error boom\"\n    (procedure \"p\" line 3)\n    invoked from within\n\"p\"")
    );
}

#[test]
fn files_roundtrip() {
    let dir = std::env::temp_dir().join(format!("rxc-tcl-api-{}", std::process::id()));
    let d = dir.display().to_string();
    let mut it = Interp::new();
    let r = it.eval(&format!(
        "file mkdir {{{d}}}\n\
         set f [open [file join {{{d}}} a.txt] w]\n\
         puts $f \"one\\ntwo\"; close $f\n\
         set f [open [file join {{{d}}} a.txt] a]; puts $f three; close $f\n\
         set f [open [file join {{{d}}} a.txt]]\n\
         set lines {{}}\n\
         while {{[gets $f line] >= 0}} {{ lappend lines $line }}\n\
         close $f\n\
         set g [glob -directory {{{d}}} -tails *.txt]\n\
         file delete -force {{{d}}}\n\
         list $lines $g [file exists {{{d}}}]"
    ));
    assert_eq!(r.ok().as_deref(), Some("{one two three} a.txt 0"));
}

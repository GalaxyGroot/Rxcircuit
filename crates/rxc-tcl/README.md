# rxc-tcl

A Tcl 8.6 interpreter (the core language only, no Tk) written in pure Rust. It uses only
std and needs no other crates. It runs XCircuit's automation scripts; see
`docs/tcl-compat.md`.

```rust
let mut it = rxc_tcl::Interp::new();
it.register("xcircuit::page", std::rc::Rc::new(|_it, args| Ok(args.join(" "))));
it.set_output(Box::new(|chan, text| eprint!("[{chan}] {text}")));
let r = it.eval("namespace eval xcircuit { page load x.ps }");
```

## API

- `Interp::new()`: core commands. `exec`, `open |pipe` and `socket` are disabled.
- `eval(script)`: evaluates at the current level (the global level when the host calls it).
  At top level, `return` gives a normal result, and `break`/`continue` outside a loop are
  errors. `exit` comes back as `Err(TclError::Exit(code))`; `catch` doesn't catch it.
- `eval_global`, `call(words)`, `has_command`.
- `register(name, CmdFn)` / `register_fn`: `name` may be qualified (`xcircuit::page`),
  and missing namespaces are created. `args[0]` is the name the command was invoked as.
  A native command may call `eval` again.
- `set_var` / `get_var` / `unset_var`: global or qualified names. `a(b)` works.
  `get_var` doesn't fire traces.
- `set_output(Box<dyn FnMut(chan, text)>)`: where `puts` to stdout/stderr goes. The text
  includes the newline.
- Limits:
  - `set_recursion_limit` (default 1000 nested proc calls)
  - `set_step_limit(Some(n))` (commands per top-level eval)
  - `set_stack_budget(bytes)` (default 1 MiB of native stack)
  - `allow_exec(bool)`
- `parse_list`, `format_list`: Tcl's exact list quoting (`TclScanElement`/`TclConvertElement`).
- `TclError`:
  - `Error { msg, info, code }`, `Return { .. }`, `Break`, `Continue`, `Other { code, value }`, `Exit(i32)`
  - constructors `TclError::msg` and `with_code`
  - accessors `.message()`, `.code()`, `.error_info()`
  - after an error, the globals `errorInfo` and `errorCode` are set.

## Safety

- No `unsafe`, no `unwrap`/`panic`.
- Every parser returns errors: scripts, lists, expressions, regexps, format/scan strings.
- Recursion is bounded two ways:
  - by proc depth (`too many nested evaluations (infinite loop?)`, as Tcl reports it);
  - by measured native stack use, checked by the script parser, the expression parser and
    evaluator, and the regexp compiler. Deep nesting therefore gives an error, not a stack
    overflow.
- Size limits:
  - strings are capped at 64 MiB (`string repeat`, `append`, `lrepeat`, `format` width, `join`, variable values);
  - a regexp match is capped at 10M backtracking steps.
- Fuzz tests (`tests/fuzz.rs`) feed in token soup, random bytes, random regexps and
  mutated corpus scripts.

**Stack budget.** A debug build uses about 25 KB of native stack per Tcl proc level; a
release build uses about 5 KB. The default 1 MiB budget suits threads with 2 MiB or more of
stack, but in debug builds it allows only about 35 nested proc levels. To get Tcl's full
1000 levels, run the interpreter on a thread with a big stack and raise the budget, e.g.
256 MiB stack / `set_stack_budget(200 << 20)`.

## Implemented

**Language.**
- The full Dodekalogue: `{*}`, backslash sequences, `$a(idx)`, `${name}`, `::` names.
- Variables and control flow:
  - `set unset incr append`
  - `if while for foreach lmap switch` (-exact/-glob/-regexp/-nocase/-matchvar/-indexvar, fallthrough, both forms)
  - `break continue`
  - `proc` (defaults, `args`), `return` (-code/-level/-options/-errorinfo/-errorcode)
  - `catch` (result and options var), `try` (on/trap/finally), `throw`, `error`
- Evaluation: `eval uplevel upvar global variable rename subst time apply`, `unknown`.
- `interp alias/aliases/recursionlimit/eval/exists`.
- `namespace`: eval current children exists delete qualifiers tail parent which export import forget origin code inscope path upvar ensemble(create).
- `expr`:
  - int/double/string semantics, `eq ne in ni`, `?:`, short-circuit `&& ||`, bitwise, `**`
  - Tcl's division and modulo rules
  - error messages as in 8.6
  - double formatting by shortest round-trip (`1.0`, `1e+20`, `0.3333333333333333`)
  - all math functions, user `tcl::mathfunc::` procs, `tcl::mathop::` commands
  - braced-expression substitution with lazy operands

**Data.**
- Lists: `list lindex lrange lappend linsert lreplace lsearch lsort lassign lreverse lrepeat lset join split concat llength`.
  - `lsearch` options: -exact -glob -regexp -all -inline -not -start -index -nocase -integer -real -sorted -bisect -subindices.
  - `lsort` options: -ascii -dictionary -integer -real -command -decreasing -index -stride -unique -indices -nocase; it is a stable merge sort.
- `dict`: create get exists set unset keys values size info append lappend incr merge remove replace for map filter update with. Order is preserved.
- `array`: set get names (-exact/-glob/-regexp) size exists unset.
- `string`: all 8.6 subcommands, including `is` with -strict and -failindex.
- `format`: flags, width, precision, `*`, `%n$`, d i u x X o b c s f e E g G.
- `scan`: d i u o x c s f e g [set] n, `*`, width, `%n$`.
- `regexp`/`regsub`: all switches except `-about` details. They run on the crate's own ARE engine (`src/regex.rs`):
  - classes, `[:alpha:]`, escapes, `\m \M \y \Y \A \Z`
  - non-greedy quantifiers and bounds, back-references
  - lookahead, `(?:)`, `***=`, embedded `(?inpwxq)`
  - Tcl's longest-overall / shortest-overall match rules.

**Environment.**
- `info`: exists commands procs body args default level script patchlevel tclversion vars globals locals complete cmdcount functions hostname nameofexecutable library sharedlibextension; `frame` is minimal.
- `source` (and `return` inside it), `package require/provide/present/ifneeded/names/versions/vcompare/vsatisfies/forget`. `Tcl` is provided as 8.6.13.
- Files and channels:
  - `file`: exists isfile isdirectory join split dirname tail rootname extension normalize mkdir delete copy rename readable writable executable size mtime atime type stat nativename pathtype separator tempfile readlink
  - `open` (modes `r w a r+ w+ a+` and the flag-list form), `gets puts read close eof flush seek tell fconfigure`; `chan` covers these
  - `glob`: -nocomplain -directory -tails -types -join -path, with `{a,b}`
  - `pwd cd`, `env` array, `tcl_platform`
- `clock seconds/milliseconds/microseconds/clicks/format/scan/add`.
- Events: `after ms`, `after ms script`, `after idle/cancel/info`, `update`, `vwait`, and `bgerror` (or stderr) for errors in events.
- `trace add/remove/info variable` (read write unset array), plus the old `trace variable/vdelete/vinfo`.
- `exit`, `pid`, `encoding system/names/convertto/convertfrom` (utf-8 and iso8859-1 only).

## Not implemented

- `binary` and `zlib`.
- `interp create` and other child interpreters (safe interps); `coroutine`/`yield`; threads.
- `exec` with redirections or pipelines. When `allow_exec(true)` is set, it runs plain argument lists only.
- `socket`; `open |cmd`; `chan pipe/create/push/pop/copy`; `fcopy`; `fileevent` (a stub).
- `trace add command/execution`: accepted but ignored.
- `array startsearch/nextelement/anymore/donesearch` and `statistics` (stubs).
- `namespace unknown` (a stub); `namespace ensemble configure`.
- `info frame` details, `info errorstack`, the `-errorstack` return option.
- `clock` time zones and locales: everything is UTC (`%Z` prints `UTC`); `clock scan` takes only `-format` with `%Y %m %d %H %M %S %s`, or integers.
- `encoding` beyond utf-8/iso8859-1; channel `-encoding` other than `binary`.
- `package unknown`, `auto_load`, `tcl_findLibrary`.

## Known differences from Tcl 8.6

- **No bignums.** Integers are i64 and wrap on overflow (`expr {9223372036854775807+1}` gives
  -9223372036854775808; Tcl gives 9223372036854775808). Literals beyond i64 become
  doubles. `int()` of a huge double saturates.
- **errorInfo is close but not always identical.** It follows the 8.6 compiled-code pattern:
  - `while executing` / `invoked from within` lines
  - `(procedure "p" line N)`, `("eval" body line N)`, `("uplevel" body line N)`, `(file "x" line N)`, `(in namespace eval "::ns" script line N)`, `("dict for" body line N)`
  - `if/while/for/foreach/switch/catch/expr/try/lmap` and `[...]` substitutions add no line of their own
  - line numbers are approximate when a command's words span several lines.
- **Regexp submatches** follow Perl-like priority, with a POSIX-style tie-break between
  overall matches of equal length. A few exotic cases differ: `regexp {(a*)+b} aaab`
  gives group 1 `aaa`; Tcl gives an empty group.
- **Element order.** `array names` and `array get` return elements in insertion order; Tcl
  uses hash order. Scripts usually `lsort` them anyway.
- `info hostname` reads `$HOSTNAME`. `info nameofexecutable` is the host program.
- `env` is a snapshot. Writing to it doesn't change the process environment.
- A plain `%d`/`%x`/`%u` in `format` uses 64 bits, as Tcl 8.6 on 64-bit Unix does (8.6 on
  Windows and Tcl 9 truncate to 32 bits).
- `trace` callbacks get errors without the `can't set ...` wrapping in some nested cases.
- `lreplace` with out-of-range indices follows 8.6.9+/TIP 505 and gives no error.
- Speed: it is a tree-walking interpreter with parse caches, roughly 10–15× slower than
  bytecode Tcl.

## Tests

- `tests/corpus/*.test`: 773 snippets with expected output from real tclsh.
  - The expected text comes from `tests/oracle/gen.py`, which runs tclsh 8.5.9 and 9.0.2 (8.6 isn't installed here).
  - When the two disagree, the case header flag records which one matches 8.6: `[v85]`, `[v90]`, or `[manual]`.
  - Known deviations are marked `[skip]`.
  - Regenerate with `python3 tests/oracle/gen.py [tclsh8.5] [tclsh9.0]`.
  - `tests/corpus.rs` replays the snippets and needs no tclsh.
- `tests/scripts.rs` runs the real scripts with stub `xcircuit::` commands: `reference/tools/probes.tcl` (all 226 probes), the `normalize` helper from `run_probe.tcl`, all 8 `make_cases.tcl` cases, and `xcircuit.tcl`, `matgen.tcl`, `pcbout.tcl`, `synopsys.tcl`, `sinusoid.tcl` and `keybindings_default.tcl`.
- `tests/api.rs` covers the API, limits and error messages. `tests/fuzz.rs` holds the fuzz tests. There are also unit tests in the modules.

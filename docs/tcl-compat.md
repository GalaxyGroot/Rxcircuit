# Tcl compatibility (decision D3)

## How the C XCircuit runs Tcl today

XCircuit has **no Tcl interpreter of its own**. It is a Tcl extension (`xcircuit.so` /
`xcircuit.dll`) loaded into the standard Tcl/Tk library:

- `xcwrap.c` `Xcircuit_Init` registers 50 `xcircuit::` commands with
  `Tcl_CreateObjCommand`.
- They are implemented in `tclxcircuit.c` (10.4k lines).
- The GUI is Tcl/Tk script: `wrapper.tcl` builds the menus, toolbar and info bar. Tk
  provides the window that the C code draws into.
- `xcircexec` is wish (Tcl + Tk); `xcircdnull` is plain Tcl with no display (batch mode).

So "keep the Tcl scripts" means two different things, and they get different answers:

| Kind of script | Examples | In Rxcircuit |
|---|---|---|
| Automation: core Tcl + `xcircuit::` commands | user scripts, `.xcircuitrc`, `matgen.tcl`, `pcbout.tcl`, `synopsys.tcl`, `sinusoid.tcl`, `ngspice.tcl`, `keybindings_default.tcl`, `resource.tcl`, `xcstartup.tcl` | **run unchanged** in `rxc-tcl` |
| GUI: Tk widgets | `wrapper.tcl` (3.5k lines), `tkcon.tcl`, `keyhelp.tcl`, `symbol.tcl`, `library.tcl`, `files.tcl`, `text.tcl`, `mousehint.tcl`, `xchelp.tcl`, `console.tcl` | **rewritten as native UI** (P8); Tk is not emulated. The files are not in this repository |

Count of Tk calls per script, which sorts them into the two groups:
- **None or almost none:** `pkgIndex` (not in this repository, like `xcargs`,
  `boot_xcircuit` and `xcircuit_start`), `panzoom`, `selection`, `sinusoid`, `xcargs`,
  `ngspice`, `boot_xcircuit`, `xcstartup`, `resource`, `keybindings_default`,
  `xcircuit_start`, `bparams`, `synopsys`, `pcbout`, `matgen`.
- **Heavy:** `wrapper` 411, `tkcon` 326, `keyhelp` 97, `symbol` 72, `library` 53,
  `files` 49, `text` 43, `xchelp` 30, `mousehint` 28, `edif` 25, `sue_xc` 11.

Scripts with a few Tk calls (`edif.tcl`, `sue_xc.tcl`, `pcbout.tcl`, `matgen.tcl`) mostly
use them for a dialog or a `tk_messageBox`. `rxc-script` can provide those few
(`tk_messageBox`, `tk_getOpenFile`, `tk_getSaveFile`) as native dialogs.

## `rxc-tcl`: a Tcl interpreter in Rust

**Is it feasible? Yes.** The Tcl language is small: the 12 syntax rules of the
"Dodekalogue" plus about 80 core commands. Scripts that only automate XCircuit use a
subset of those.

- Pure Rust: no C, works on Windows/macOS/Linux and in WASM.
- Each Rxcircuit engine command is also registered as `xcircuit::<name>`. `rxc-script`
  parses XCircuit's existing argument syntax (`page load`, `netlist write spice`, ...), so
  old scripts don't change.
- The interpreter is untrusted-input safe: no panics, recursion and size limits.
- `exec`, `open |pipe` and sockets are off by default, so a library file can't run
  programs. Turning them on is a setting.

Scope, in the order needed:

1. **Language:** parser, `$`/`[]`/`\` substitution, `{*}`, `expr` (Tcl's operators and
   math functions, integer/double, big integers optional), `set`, `incr`, `append`,
   `if`/`while`/`for`/`foreach`/`switch`/`break`/`continue`, `proc`, `return -code`,
   `catch`, `try`/`finally`, `error`, `uplevel`, `upvar`, `global`, `variable`,
   `namespace` (eval, current, import/export, qualifiers: `xcircuit::` needs them),
   `rename`, `interp alias` (used by `xcircuit.tcl`), `unknown`.
2. **Data:** `list`, `lindex`, `lrange`, `lappend`, `linsert`, `lreplace`, `lsearch`,
   `lsort`, `llength`, `lassign`, `lmap`, `join`, `split`, `concat`, `dict`, `array`,
   `string` (all common subcommands), `format`, `scan`, `regexp`/`regsub` (Tcl ARE syntax
   on top of the `regex` crate; back-references are the hard part), `binary` (subset),
   `subst`.
3. **Environment:** `info` (exists, commands, procs, body, args, level, script,
   patchlevel), `source`, `package require`/`provide` (built-in packages), `file` (native),
   `open`/`gets`/`puts`/`read`/`close` (files, stdout/stderr), `glob`, `pwd`, `cd`, `env`,
   `clock` (seconds, format subset), `after` (with the UI event loop), `trace add variable`
   (used by `remote.tcl` and the indicators).

Not planned: Tk, threads, `interp create` (safe interps), `coroutine`, `zlib`, `chan`
transforms. They can be added if a real script needs one.

### Build or reuse?

- **molt** (a Tcl subset in Rust) exists. Check its maintenance, license and coverage
  (namespaces, `upvar`, `regexp`) in P6-1 before writing our own. If it's close, fork it;
  otherwise write `rxc-tcl`. The interpreter core is about 8–15k lines of Rust; most of the
  work is matching Tcl's exact behavior.
- **Testing:**
  - a chosen subset of Tcl's own test suite (`tests/*.test`, run through a small `tcltest`
    shim);
  - the P0-6 API probes: every `xcircuit::` command, same result as C;
  - the P6-3 scripts: same output as under the C XCircuit.

### What users get

- Their `.xcircuitrc`, key-binding scripts and automation scripts keep working.
- The same scripts also run headless in the CLI (`rxcircuit run script.tcl file.ps`) and
  through MCP (`eval_tcl`).
- Scripts that build Tk windows need rewriting. Rxcircuit can provide a small dialog API,
  `rxc::dialog`, for that.

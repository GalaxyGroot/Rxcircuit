# Rxcircuit: instructions for agents

Rxcircuit is a Rust reimplementation of XCircuit (the C/Tcl/Tk program in `../src` and
`../build_win32`). It is the same program with the same file format, netlists and Tcl
scripting, minus Tk.

## Start every session here

1. Read `docs/plan.md`: the decisions, the source map, and the next open task.
2. Work only on the task the user gives you, or the next open task in `docs/plan.md` **when
   the user asks you to continue**. Don't start the next phase on your own.
3. Loop: plan → implement + test → verify against the reference → update `docs/plan.md`
   (tick the task, add a revision-history line).
4. Ask before anything listed in plan.md › "Decisions that are the user's", and before
   committing or pushing.

## Non-negotiables

- **The C XCircuit is the reference.** Behavior questions are answered by the C source
  (`../src`) and by `reference/expected/`, not by guessing. A difference from the reference
  is a bug unless `docs/plan.md` records a decision.
- **File compatibility:** read every file XCircuit reads; write files the C XCircuit loads
  unchanged (decision D5).
- **Never crash:** no `unwrap`/`expect`/`panic!`/`todo!` in shipped code (clippy denies
  them). Files, scripts, MCP messages and command parameters are untrusted: no unchecked
  indexing, no division by a possible zero, size limits on input, finite-float checks.
  Every parser gets a fuzz test.
- **No `unsafe`**, except in one OS-call crate, per function, with a `// SAFETY:` comment.
- **Everything is a command** (`rxc-engine`): UI, CLI, Tcl (`xcircuit::`) and MCP all run
  the same commands. Commands are atomic and undoable.
- **Layering:** a crate depends only on lower layers (see the source map). Nothing below
  the UI crate uses the GUI toolkit. Native-only code goes behind
  `cfg(not(target_arch = "wasm32"))`.
- **Tcl:** `rxc-tcl` is pure Rust. `exec`, pipes and sockets are off by default.
- **License:** MIT (D2). Every `.rs` file starts with `// SPDX-License-Identifier: MIT`; dependencies must be permissive (`cargo xtask licences`). Ported code starts with `// Ported from xcircuit src/<file>
  (<function>)`.
- **Quality gates before every commit** (once P1-1 exists): `cargo xtask ci` (fmt, clippy
  `-D warnings`, tests, layers, licences) and, for format/netlist/render work,
  `refcheck.py compare` against `reference/expected/`.

## Reference tools

| Tool | Use |
|---|---|
| `reference/build_reference.sh` | build the C XCircuit in Docker (linux/amd64) and regenerate `reference/expected/` |
| `reference/tools/gen_reference.tcl` | what is generated per file (load, round-trip save, SVG, netlists, facts) |
| `reference/tools/refcheck.py compare A B` | normalized comparison of two output trees (dates, versions, run paths masked) |
| `reference/tools/refcheck.py verify reference/corpus` | the corpus matches its manifest; never edit corpus files, add new ones and re-run `manifest` |

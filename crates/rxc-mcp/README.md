# rxc-mcp: drive Rxcircuit from Claude Code (MCP)

`rxc-mcp` is an MCP (Model Context Protocol) server for Rxcircuit. Claude Code (or any
MCP client) can use it to open and save XCircuit files, export SVG/PDF, render pages to
PNG, write netlists, undo and redo, and run any Tcl or `xcircuit::` command.

```
Claude Code ──stdio (MCP, JSON-RPC 2.0, one message per line)──► rxcircuit mcp
                                                       (in-process engine + rxc-tcl)
```

It is the Rust counterpart of `../xc_mcp` (the Python server that drives a running C
XCircuit through a socket). It offers the same tools with the same arguments, so existing
prompts still work. Rxcircuit has no window yet, so the server holds the document itself:
one session (an `rxc_script::Script` on one engine) serves every tool, and every change
can be undone.

## Register with Claude Code

```bash
cargo build --release -p rxc-cli
claude mcp add rxcircuit --scope user -- /path/to/Rxcircuit/target/release/rxcircuit mcp
```

The library directory (fonts, `.lps` libraries) is `XCIRCUIT_LIB_DIR` if it is set,
otherwise `runtime/lib` in the source tree, the same as the other `rxcircuit`
commands:

```bash
claude mcp add rxcircuit --scope user -e XCIRCUIT_LIB_DIR=/path/to/Rxcircuit/runtime/lib -- /path/to/rxcircuit mcp
```

## Tools

| Tool | Arguments | Does |
|---|---|---|
| `list_servers` | | The one in-process session |
| `xcircuit_status` | | Current page, pages in use, file name, undo/redo depth |
| `eval_tcl` | `script` | Run Tcl / `xcircuit::` commands; returns the result and the printed output |
| `open_file` | `path` | `page load` |
| `save_file` | `path`? | `page save [path]` |
| `export_svg` | `path`? | SVG of the current page, returned inline (up to 1 MB); optionally also written to a file |
| `write_netlist` | `format` (spice, flatspice, sim, flatsim, pcb), `path`? | Writes the netlist and returns its text |
| `search_functions` | `query`, `kind`?, `limit`? | Search the catalog (commands, functions, menus, procs) |
| `describe_function` | `name`, `kind`? | Full catalog entry |
| `run_function` | `name`, `value`? | `xcircuit::action` (key-binding functions) |
| `run_menu` | `path`, `allow_dialog`? | Run a menu entry, e.g. `Edit > Rotate/Flip > Flip Horizontal` |
| `list_live` | `what` (commands, functions, menus) | What the session has now, including custom key bindings |
| `undo`, `redo` | | One step |
| `render` | `page`?, `width`?, `height`?, `dpi`? | The page as a PNG image (MCP image content) |
| `export_pdf` | `path`, `pages`?, `all`? | PDF of the current page, some pages, or all pages |

Every tool that `xc_mcp` gives a `server_id` also accepts one here and ignores it.

`run_menu` follows the same rules as `xc_mcp`. It refuses Quit and Close Window. It
refuses entries that open a dialog unless `allow_dialog` is true, and refuses them even
then, because there is no window to show the dialog in; the error names the commands to
use instead. Menu entries that press a toolbar button work on the current selection.
Without a selection, the button would start a pointer mode, which needs a window.

## Safety

- MCP messages are untrusted input. Lines are limited to 16 MiB. The JSON parser is strict,
  limits nesting to 64 levels and never panics (it has a fuzz test). Arguments are checked
  against the tool schemas, and unknown arguments are refused.
- Tcl runs in `rxc-tcl`, with `exec`, pipes and sockets off. `exit`, `quit`,
  `quitnocheck` and reading `stdin` (the MCP channel) are refused. `puts` output is
  captured, not written to stdout. One call may run at most 20 million Tcl commands, and
  `after` sleeps are limited to 10 s.
- Scripts can read and write files with the user's permissions, the same as with `xc_mcp`.

## Tests

```bash
cargo test -p rxc-mcp
```

The tests cover the protocol handshake, the error codes, the tool schemas, the catalog
search, each tool on the corpus examples, the `run_menu` refusals, render/PDF, the limits,
stdio framing, and fuzzing of the JSON parser and the server. They are adapted from
`xc_mcp/tests/test_xc_mcp.py`.

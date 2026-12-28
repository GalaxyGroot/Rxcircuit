# rxc-mcp: drive Rxcircuit from Claude Code (MCP)

`rxc-mcp` is an MCP (Model Context Protocol) server for Rxcircuit. Claude Code (or any
MCP client) can use it to open and save XCircuit files, export SVG/PDF, render pages to
PNG, write netlists, undo and redo, and run any Tcl or `xcircuit::` command, or any
`rxcircuit` command line. It works on the drawing in an open window, or on one of its own.

```
Claude Code ──stdio (MCP, JSON-RPC 2.0, one message per line)──► rxcircuit mcp
                                                       (in-process engine + rxc-tcl)

Claude Code ──stdio──► rxcircuit mcp --attach ──127.0.0.1 + token──► the open window
```

It is the Rust counterpart of `xc_mcp` (the Python server that drives a running C
XCircuit through a socket). It offers the same tools with the same arguments, so existing
prompts still work. Every change can be undone.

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

## Work in the open window

1. In Rxcircuit, choose **File > Rxcircuit MCP Server** and press **Start**. Leave the port
   empty (the system chooses one) or enter a number. `rxcircuit gui --mcp-serve [port]`
   opens the window with the server already running.
2. Register the window's server once:

```bash
claude mcp add rxcircuit-window --scope user -- /path/to/rxcircuit mcp --attach
```

The tools then act on the drawing in the window: you see each change at once and can go on
drawing yourself. If several windows run a server, `--attach` takes the newest;
`--attach rxcircuit-<process id>` chooses one. After the window or its server was closed,
start it again and reconnect the client (`/mcp` in Claude Code).

## Tools

| Tool | Arguments | Does |
|---|---|---|
| `list_servers` | | The session: the open window, or the one in-process |
| `xcircuit_status` | | Current page, pages in use, file name, undo/redo depth |
| `eval_tcl` | `script` | Run Tcl / `xcircuit::` commands; returns the result and the printed output |
| `open_file` | `path`, `replace`? (window) | `page load`; in a window it refuses to replace unsaved changes unless `replace` is true |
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
| `run_command` | `args`, `dir`?, `timeout`? | Any `rxcircuit` command line (`["help"]` lists them) as its own process, with its output; `gui` opens a window |
| `window_image` | | A picture of the window (`--attach` only) |

Every tool that `xc_mcp` gives a `server_id` also accepts one here and ignores it.

`run_menu` follows the same rules as `xc_mcp`. It refuses Quit and Close Window. It
refuses entries that open a dialog unless `allow_dialog` is true; the dialog then opens in
the window for the user to answer. Without a window it refuses them always, and the error
names the commands to use instead. Menu entries that press a toolbar button work on the current selection.
Without a selection, the button would start a pointer mode, which needs a window.

## Safety

- MCP messages are untrusted input. Lines are limited to 16 MiB. The JSON parser is strict,
  limits nesting to 64 levels and never panics (it has a fuzz test). Arguments are checked
  against the tool schemas, and unknown arguments are refused.
- Tcl runs in `rxc-tcl`, with `exec`, pipes and sockets off. `exit`, `quit`,
  `quitnocheck` and reading `stdin` (the MCP channel) are refused. `puts` output is
  captured, not written to stdout. One call may run at most 20 million Tcl commands, and
  `after` sleeps are limited to 10 s.
- The window's server is off until you start it. It listens on 127.0.0.1 only, serves one
  client at a time and closes connections that do not start with its token (128 random
  bits). Port and token are in `mcp/rxcircuit-<process id>.json` in Rxcircuit's
  configuration folder, readable by you only and deleted when the server stops.
- `run_command` runs only the `rxcircuit` program itself, without a shell, and stops it
  after `timeout` seconds (120 unless given).
- Scripts can read and write files with the user's permissions, the same as with `xc_mcp`.

## Tests

```bash
cargo test -p rxc-mcp
```

The tests cover the protocol handshake, the error codes, the tool schemas, the catalog
search, each tool on the corpus examples, the `run_menu` refusals, render/PDF, the limits,
stdio framing, and fuzzing of the JSON parser and the server. The window's server is tested
in `rxc-ui` (`tests_mcp.rs`), `run_command` in `rxc-cli`. They are adapted from
`xc_mcp/tests/test_xc_mcp.py`.

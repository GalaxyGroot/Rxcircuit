// SPDX-License-Identifier: MIT
//! Keep Claude Code's registration of the Rxcircuit MCP server pointing at the program that
//! is running: after a new download lives in another folder, the old path would still be
//! started. Only an existing `rxcircuit … mcp` entry is changed, and only its path.

use rxc_mcp::json::{self, Json};
use std::path::{Path, PathBuf};

/// Claude Code's user configuration.
fn config_path() -> Option<PathBuf> {
    let dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .or_else(|| std::env::var_os("HOME"))
        .or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(PathBuf::from(dir).join(".claude.json"))
}

/// The command of server entry `name`, if it runs `<some>/rxcircuit mcp` (or
/// `mcp --attach`).
fn old_command<'a>(servers: Option<&'a Json>, name: &str, cli: &str) -> Option<&'a str> {
    let entry = servers?.get(name)?;
    let command = entry.get("command")?.as_str()?;
    let program = command.rsplit(['/', '\\']).next()?;
    let ours = matches!(program, "rxcircuit" | "rxcircuit.exe" | "rxcircuit-bin");
    let args = entry.get("args")?.as_array()?;
    let args: Vec<_> = args.iter().map(|a| a.as_str().unwrap_or("")).collect();
    let serves = matches!(args[..], ["mcp"] | ["mcp", "--attach", ..]);
    (ours && serves && command != cli).then_some(command)
}

/// `config` with the outdated paths replaced by `cli`; `None` when there is nothing to do.
/// The rest of the text is kept byte for byte.
fn repointed(config: &str, cli: &str) -> Option<String> {
    let root = json::parse(config).ok()?;
    let projects = root.get("projects").and_then(Json::as_object);
    let entries = std::iter::once(&root).chain(projects.into_iter().flatten().map(|p| &p.1));
    let new = Json::str(cli).to_json();
    let mut text = config.to_string();
    for scope in entries {
        for name in ["rxcircuit", "rxcircuit-window"] {
            if let Some(old) = old_command(scope.get("mcpServers"), name, cli) {
                text = text.replace(&Json::str(old).to_json(), &new);
            }
        }
    }
    (text != config).then_some(text)
}

/// Rewrite the file through a temporary copy (which keeps its permissions), unless it
/// changed meanwhile.
fn update(path: &Path, cli: &str) -> std::io::Result<bool> {
    let old = std::fs::read_to_string(path)?;
    let Some(new) = repointed(&old, cli) else {
        return Ok(false);
    };
    let tmp = path.with_extension("json.rxcircuit");
    std::fs::copy(path, &tmp)?;
    let done = std::fs::write(&tmp, new)
        .and_then(|_| std::fs::read_to_string(path))
        .and_then(|now| {
            if now == old {
                std::fs::rename(&tmp, path).map(|_| true)
            } else {
                Ok(false)
            }
        });
    let _ = std::fs::remove_file(&tmp);
    done
}

/// Point an existing registration at the running program. Returns a message when it did.
pub(crate) fn refresh() -> Option<String> {
    let cli = crate::cli_program()?;
    let done = update(&config_path()?, &cli);
    match done {
        Ok(true) => Some("Claude Code's rxcircuit MCP server now uses this program".into()),
        Ok(false) => None,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(format!("cannot update the MCP registration: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::{repointed, update};

    const CONFIG: &str = r#"{
  "token": "keep \u00e9",
  "mcpServers": {
    "rxcircuit": {"type": "stdio", "command": "C:\\old\\rxcircuit.exe", "args": ["mcp"], "env": {"A": "1"}},
    "rxcircuit-window": {"command": "/older/rxcircuit", "args": ["mcp", "--attach"]},
    "other": {"command": "C:\\old\\other.exe", "args": ["mcp"]}
  },
  "projects": {"p": {"mcpServers": {"rxcircuit": {"command": "/older/rxcircuit", "args": ["mcp"]}}}}
}"#;

    #[test]
    fn only_the_rxcircuit_paths_change() {
        let want = CONFIG
            .replace(r"C:\\old\\rxcircuit.exe", r"D:\\new\\rxcircuit.exe")
            .replace("/older/rxcircuit", r"D:\\new\\rxcircuit.exe");
        assert_eq!(repointed(CONFIG, r"D:\new\rxcircuit.exe"), Some(want));
    }

    #[test]
    fn nothing_is_added_or_rewritten_without_need() {
        assert_eq!(repointed(r#"{"mcpServers": {}}"#, "/n/rxcircuit"), None);
        assert_eq!(repointed("not json", "/n/rxcircuit"), None);
        let current = r#"{"mcpServers":{"rxcircuit":{"command":"/n/rxcircuit","args":["mcp"]}}}"#;
        assert_eq!(repointed(current, "/n/rxcircuit"), None);
        // somebody's own wrapper is left alone
        let wrapper = r#"{"mcpServers":{"rxcircuit":{"command":"uv","args":["run"]}}}"#;
        assert_eq!(repointed(wrapper, "/n/rxcircuit"), None);
    }

    #[test]
    fn the_file_is_replaced_and_no_copy_stays() {
        let dir = std::env::temp_dir().join(format!("rxc-register-{}", std::process::id()));
        assert!(std::fs::create_dir_all(&dir).is_ok());
        let file = dir.join(".claude.json");
        assert!(std::fs::write(&file, CONFIG).is_ok());
        assert_eq!(update(&file, "/n/rxcircuit").ok(), Some(true));
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        assert!(text.contains(r#""command": "/n/rxcircuit""#));
        assert_eq!(std::fs::read_dir(&dir).map(Iterator::count).ok(), Some(1));
        assert_eq!(update(&file, "/n/rxcircuit").ok(), Some(false));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

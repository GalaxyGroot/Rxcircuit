// SPDX-License-Identifier: MIT
//! The Tcl Console's `help` command, from the function catalog the MCP server uses.

use rxc_mcp::catalog::{Catalog, Entry};

const HOW: &str = "help <name>      usage and description of one (help wire, help Rotate)\n\
help <word>      everything that mentions a word\n\
help functions   the key functions and their default keys\n\
help menus       the menu entries";

/// The first sentence of a description, cut to a line.
fn brief(e: &Entry) -> String {
    let d = e
        .field("description")
        .or_else(|| e.field("usage"))
        .unwrap_or("");
    let d = d.lines().next().unwrap_or("");
    let d = d.split(". ").next().unwrap_or("").trim_end_matches('.');
    if d.chars().count() > 70 {
        format!("{}...", d.chars().take(67).collect::<String>())
    } else {
        d.to_string()
    }
}

/// The catalog's default keys, as menus show them.
fn keys(e: &Entry) -> String {
    e.list("keys")
        .into_iter()
        .filter(|k| *k != "Redo" && *k != "Undo")
        .map(crate::menus::pretty_key)
        .collect::<Vec<_>>()
        .join(", ")
}

fn short(name: &str) -> &str {
    name.strip_prefix("xcircuit::").unwrap_or(name)
}

fn row(e: &Entry) -> String {
    match e.kind.as_str() {
        "function" => format!("{:<28} {}", e.name, keys(e)),
        "menu" => format!("{:<52} {}", e.name, keys(e)),
        _ => format!("{:<28} {}", short(&e.name), brief(e)),
    }
    .trim_end()
    .to_string()
}

fn rows<'a>(list: impl IntoIterator<Item = &'a Entry>) -> String {
    list.into_iter().map(row).collect::<Vec<_>>().join("\n")
}

fn detail(e: &Entry) -> String {
    let mut out = vec![format!("{} ({})", e.name, e.kind)];
    for (label, key) in [("usage", "usage"), ("runs", "tcl")] {
        if let Some(v) = e.field(key).filter(|v| !v.is_empty()) {
            out.push(format!("{label}: {v}"));
        }
    }
    let options = e.list("options");
    if !options.is_empty() {
        out.push(format!("options: {}", options.join(", ")));
    }
    let keys = keys(e);
    if !keys.is_empty() {
        out.push(format!("default keys: {keys}"));
    }
    if let Some(d) = e.field("description").filter(|d| !d.is_empty()) {
        out.push(d.to_string());
    }
    out.join("\n")
}

/// The answer to `help` with the words `args`.
pub fn help(args: &[String]) -> Result<String, String> {
    let catalog = Catalog::embedded()?;
    let topic = args.join(" ");
    Ok(match topic.trim() {
        "" => format!(
            "Commands (each is xcircuit::<name>):\n\n{}\n\n{HOW}",
            rows(catalog.kind("commands"))
        ),
        "functions" => format!(
            "Key functions (run one with: xcircuit::action <name>):\n\n{}",
            rows(catalog.kind("functions"))
        ),
        "menus" => rows(catalog.kind("menus")),
        t => match catalog.find(t, None) {
            Some(e) => detail(e),
            None => match catalog.search(t, None, 30) {
                Ok(found) if !found.is_empty() => rows(found),
                _ => format!("Nothing found for \"{t}\".\n\n{HOW}"),
            },
        },
    })
}

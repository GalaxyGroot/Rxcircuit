// SPDX-License-Identifier: MIT
//! Other commands: action, standardaction, start, tag, refresh, loadfont, cursor,
//! bindkey, filerecover, quit, quitnocheck, eventmode, zoom, pan, here, spice, simple.
//!
//! Ported from xcircuit src/tclxcircuit.c (xctcl_action, xctcl_standardaction,
//! xctcl_tag, xctcl_refresh, xctcl_font, xctcl_cursor, xctcl_bind, xctcl_filerecover,
//! xctcl_quit, xctcl_promptquit, xctcl_eventmode, xctcl_zoom, xctcl_pan, xctcl_here),
//! src/ngspice.c (xctcl_spice) and src/events.c (functiondispatch).

use crate::args::*;
use crate::cmds_elem::append_element;
use crate::{err, ok, with_ev, Cx, Handler, Res};
use rxc_engine::keys::{self, KeyBindings};
use rxc_engine::{Undo, ALL_TYPES, EVENT_MODES, FONTOVERRIDE, KEYOVERRIDE};
use rxc_tcl::format_list;

pub(crate) fn handler(name: &str) -> Option<Handler> {
    Some(match name {
        "action" => action,
        "standardaction" => standardaction,
        "start" => start,
        "tag" => tag,
        "refresh" => refresh,
        "loadfont" => loadfont,
        "cursor" => cursor,
        "bindkey" => bindkey,
        "filerecover" => filerecover,
        "quit" | "quitnocheck" => quit,
        "eventmode" => eventmode,
        "zoom" => zoom,
        "pan" => pan,
        "here" => here,
        "spice" => spice,
        "simple" => simple,
        _ => return None,
    })
}

fn arg(objv: &[String], i: usize) -> &str {
    objv.get(i).map(String::as_str).unwrap_or("")
}

/// `functiondispatch` for the functions that make sense without a window.
fn dispatch_function(cx: &mut Cx, f: i32, value: i16) {
    let name = keys::func_to_string(f).unwrap_or("");
    let cursor = cx.e.cursor;
    match name {
        "Page" => {
            if value < 0 || value as usize > cx.e.doc.pages.len() {
                cx.e.wprintf(format!("Page {value} out of range."));
            } else {
                let _ = cx.e.new_page((value as usize).saturating_sub(1));
            }
        }
        "Undo" => {
            cx.e.undo();
        }
        "Redo" => {
            cx.e.redo();
        }
        "Delete" => {
            let _ = with_ev!(cx, |e, ev| e.atomic("Delete", Undo::Record, |e| {
                e.delete_command(ev);
                Ok(())
            }));
        }
        "Rotate" => {
            let _ = with_ev!(cx, |e, ev| e.atomic("Rotate", Undo::Record, |e| {
                e.rotate_selection(value as f32, cursor, ev);
                Ok(())
            }));
        }
        "Flip X" | "Flip Y" => {
            let h = name == "Flip X";
            let _ = with_ev!(cx, |e, ev| e.atomic("Flip", Undo::Record, |e| {
                e.flip_selection(h, cursor, ev);
                Ok(())
            }));
        }
        "Select" => {
            with_ev!(cx, |e, ev| e.select_at_cursor(ALL_TYPES, ev));
        }
        "Unselect" => cx.e.unselect_all(),
        "Push" => {
            let _ = with_ev!(cx, |e, ev| e.push(ev));
        }
        "Pop" => cx.e.pop(),
        "Join" => {
            let _ = with_ev!(cx, |e, ev| e
                .atomic("Join", Undo::Record, |e| Ok(e.join_selection(ev))));
        }
        "Unjoin" => {
            let _ = with_ev!(cx, |e, ev| e.atomic("Unjoin", Undo::Record, |e| {
                e.unjoin_selection(ev);
                Ok(())
            }));
        }
        "Swap" => with_ev!(cx, |e, ev| e.swapschem(false, None, None, ev)),
        "Text" | "Pin Label" | "Pin Global" | "Info Label" => {
            let pin = match name {
                "Pin Label" => rxc_model::LOCAL,
                "Pin Global" => rxc_model::GLOBAL,
                "Info Label" => rxc_model::INFO,
                _ => 0,
            };
            with_ev!(cx, |e, ev| e.text_button(pin, ev));
        }
        "Edit" => with_ev!(cx, |e, ev| e.edit_selected_label(ev)),
        "Text Return" | "Text Delete" | "Text Right" | "Text Left" | "Text Up" | "Text Down"
        | "Text Home" | "Text End" | "Superscript" | "Subscript" | "Normalscript" | "Underline"
        | "Overline" | "Halfspace" | "Quarterspace" | "Tab Stop" | "Tab Forward"
        | "Tab Backward" | "Linebreak" => {
            use rxc_engine::text::TextKey;
            use rxc_model::StringPart;
            let k = match name {
                "Text Return" => TextKey::Return,
                "Text Delete" => TextKey::Delete,
                "Text Right" => TextKey::Right,
                "Text Left" => TextKey::Left,
                "Text Up" => TextKey::Up,
                "Text Down" => TextKey::Down,
                "Text Home" => TextKey::Home,
                "Text End" => TextKey::End,
                "Superscript" => TextKey::Insert(StringPart::Superscript),
                "Subscript" => TextKey::Insert(StringPart::Subscript),
                "Normalscript" => TextKey::Insert(StringPart::NormalScript),
                "Underline" => TextKey::Insert(StringPart::Underline),
                "Overline" => TextKey::Insert(StringPart::Overline),
                "Halfspace" => TextKey::Insert(StringPart::HalfSpace),
                "Quarterspace" => TextKey::Insert(StringPart::QtrSpace),
                "Tab Stop" => TextKey::Insert(StringPart::TabStop),
                "Tab Forward" => TextKey::Insert(StringPart::TabForward),
                "Tab Backward" => TextKey::Insert(StringPart::TabBackward),
                _ => TextKey::Insert(StringPart::Return(0)),
            };
            with_ev!(cx, |e, ev| e.labeltext(k, ev));
        }
        "Redraw" | "View" | "Zoom In" | "Zoom Out" | "Pan" => cx.e.refresh(),
        "Snap" | "Nothing" | "Cancel" => {}
        _ => {
            // Everything else runs as the key-binding function of the editing tools
            // (Exchange, Attach, Virtual Copy, the catalog and text functions, ...),
            // where it is compatible with the current event mode.
            let r = with_ev!(cx, |e, ev| e.function(name, value, ev));
            cx.e.ui_requests.extend(r.requests);
        }
    }
}

fn action(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    if !(2..=4).contains(&objc) {
        return err("Usage: action <action_name> [<value>]\n");
    }
    let mut value: i16 = 0;
    let f = keys::string_to_func(arg(objv, 1), Some(&mut value));
    if objc >= 3 {
        value = get_int(arg(objv, 2)).map_err(Some)? as i16;
    }
    if f < 0 {
        cx.e.wprintf("Error:  \"(null)\" is not a known function!");
    } else {
        dispatch_function(cx, f, value);
    }
    cx.done(objv, None)
}

fn standardaction(_cx: &mut Cx, objv: &[String]) -> Res {
    let usage = "Usage: standardaction <button_num> up|down [<keystate>]\nor standardaction <keycode> up|down [<keystate>]\n";
    let objc = objv.len();
    if objc != 3 && objc != 4 {
        return err(usage);
    }
    if get_int(arg(objv, 1)).is_err()
        || get_index(arg(objv, 2), &["up", "down"], "direction", false).is_err()
    {
        return err(usage);
    }
    if objc == 4 && get_int(arg(objv, 3)).is_err() {
        return err(usage);
    }
    err("standardaction needs a window (not available in batch mode)")
}

fn start(cx: &mut Cx, objv: &[String]) -> Res {
    cx.done(objv, None)
}

fn tag(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    if objc != 2 && objc != 3 {
        return Err(Some(String::new()));
    }
    let key = arg(objv, 1).to_string();
    if objc == 2 {
        return ok(cx.table.borrow().get(&key).cloned().unwrap_or_default());
    }
    let v = arg(objv, 2);
    if v.is_empty() {
        cx.table.borrow_mut().remove(&key);
    } else {
        cx.table.borrow_mut().insert(key, v.to_string());
    }
    Ok(Some(String::new()))
}

fn refresh(cx: &mut Cx, objv: &[String]) -> Res {
    if objv.len() != 1 {
        return err(wrong_args(objv, 1, "(no arguments)"));
    }
    cx.e.refresh();
    cx.done(objv, None)
}

fn loadfont(cx: &mut Cx, objv: &[String]) -> Res {
    if objv.len() != 2 {
        return err(wrong_args(objv, 1, "fontname"));
    }
    let name = arg(objv, 1);
    if name == "override" {
        cx.e.flags |= FONTOVERRIDE;
        return Ok(Some(String::new()));
    }
    if cx.e.flags & FONTOVERRIDE == 0 {
        cx.e.flags |= FONTOVERRIDE;
        rxc_format::fonts::loadfontfile(&mut cx.e.doc, &cx.e.env, name);
        rxc_format::fonts::loadfontfile(&mut cx.e.doc, &cx.e.env, "Helvetica");
    }
    let r = rxc_format::fonts::loadfontfile(&mut cx.e.doc, &cx.e.env, name);
    let fam =
        cx.e.doc
            .fonts
            .last()
            .map(|f| f.family.clone())
            .unwrap_or_default();
    match r {
        1 => cx.done(objv, Some(fam)),
        0 => Ok(Some(String::new())),
        _ => Err(Some(String::new())),
    }
}

fn cursor(cx: &mut Cx, objv: &[String]) -> Res {
    if objv.len() != 2 {
        return err(wrong_args(objv, 1, "cursor name"));
    }
    get_index(
        arg(objv, 1),
        &[
            "arrow", "cross", "scissors", "copy", "rotate", "edit", "text", "circle", "question",
            "wait", "hand",
        ],
        "cursor name",
        false,
    )
    .map_err(Some)?;
    cx.done(objv, None)
}

fn bindkey(cx: &mut Cx, objv: &[String]) -> Res {
    let mut v: Vec<String> = objv.to_vec();
    if v.len() == 2 && arg(&v, 1) == "override" {
        cx.e.flags |= KEYOVERRIDE;
        return Ok(Some(String::new()));
    }
    if cx.e.flags & KEYOVERRIDE == 0 {
        let d = KeyBindings::defaults();
        // default bindings go under any bindings made before
        let mut list = d.list;
        list.extend(cx.e.keys.list.iter().cloned());
        cx.e.keys.list = list;
        cx.e.flags |= KEYOVERRIDE;
    }
    if v.len() == 1 {
        return ok(format_list(&keys::FUNCTION_NAMES));
    } else if v.len() > 5 {
        return err(wrong_args(
            objv,
            1,
            "[<key> [<window>] [<command> [<value>|forget]]]",
        ));
    }
    let mut compat = false;
    if v.len() > 1 && arg(&v, 1).starts_with("-comp") {
        v.remove(1);
        compat = true;
    }
    let keyname = arg(&v, 1).to_string();
    let mut keyws = keys::string_to_key(&keyname);
    let mut func = -1;
    let mut objc = v.len();
    if objc == 3 && keyname.starts_with("-func") {
        keyws = -1;
        func = keys::string_to_func(arg(&v, 2), None);
        objc = 2;
        if func == -1 {
            return err("Invalid function name\n");
        }
    } else if objc == 2 && keyws == 0 {
        keyws = -1;
        func = keys::string_to_func(&keyname, None);
    }
    if (keyws == -1 || keyws == 0) && func == -1 {
        let mut m = "Invalid key name ".to_string();
        append_element(&mut m, &keyname);
        return err(m);
    }
    if objc == 2 {
        let r = if keyws == -1 {
            cx.e.keys.function_keys(None, func)
        } else if compat {
            cx.e.keys
                .bound_function(keyws)
                .and_then(|(f, _)| keys::func_to_string(f))
                .unwrap_or("Nothing")
                .to_string()
        } else {
            cx.e.keys.key_functions(None, keyws)
        };
        return ok(r);
    }
    if objc < 3 {
        return err("Usage: bindkey <key> [<function>]\n");
    }
    let cmd = arg(&v, 2);
    let func = if cmd.is_empty() {
        -1
    } else {
        keys::string_to_func(cmd, None)
    };
    let mut value: i16 = -1;
    if objc == 4 {
        match get_int(arg(&v, 3)) {
            Ok(x) => value = x as i16,
            Err(m) => {
                if arg(&v, 3) != "forget" {
                    return err(m);
                }
                return if cx.e.keys.remove(None, keyws, func) == 0 {
                    Ok(Some(String::new()))
                } else {
                    err("Key/Function pair not found in binding list.\n")
                };
            }
        }
    }
    if cx.e.keys.add(None, keyws, func, value) == 1 {
        return err("Key is already bound to a command.\n");
    }
    cx.done(objv, None)
}

fn filerecover(cx: &mut Cx, objv: &[String]) -> Res {
    if objv.len() != 1 {
        return err(wrong_args(objv, 1, "(no arguments)"));
    }
    cx.done(objv, None)
}

fn quit(cx: &mut Cx, objv: &[String]) -> Res {
    if objv.len() != 1
        && !arg(objv, 0).to_ascii_lowercase().starts_with("intr")
        && arg(objv, 0).ends_with("quit")
    {
        return err(wrong_args(objv, 1, "(no arguments)"));
    }
    cx.done(objv, None)
}

fn eventmode(cx: &mut Cx, objv: &[String]) -> Res {
    if objv.len() != 1 {
        return Err(Some(String::new()));
    }
    ok(EVENT_MODES.get(cx.e.eventmode).copied().unwrap_or("normal"))
}

fn zoom(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    if objc == 1 {
        cx.e.refresh();
    } else if get_double(arg(objv, 1)).is_err() {
        let idx = get_index(
            arg(objv, 1),
            &["in", "out", "view", "factor"],
            "option",
            false,
        )
        .map_err(|_| Some(wrong_args(objv, 1, "option ?arg ...?")))?;
        match idx {
            0..=2 => cx.e.refresh(),
            _ => {
                if objc == 2 {
                    return cx.done(objv, Some(fmt_f32(cx.e.settings.zoomfactor)));
                } else if objc != 3 {
                    return err(wrong_args(objv, 1, "option ?arg ...?"));
                }
                let mut f = if arg(objv, 2) == "default" {
                    1.5
                } else {
                    let f = get_double(arg(objv, 2)).map_err(Some)?;
                    if f <= 0.0 {
                        return err("Negative/Zero zoom factors not allowed.");
                    }
                    f
                };
                if f < 1.0 && f > 0.0 {
                    f = 1.0 / f;
                }
                if f as f32 != cx.e.settings.zoomfactor {
                    cx.e.wprintf(format!(
                        "Zoom factor changed from {:2.1} to {:2.1}",
                        cx.e.settings.zoomfactor, f as f32
                    ));
                    cx.e.settings.zoomfactor = f as f32;
                }
            }
        }
    } else {
        cx.e.refresh();
    }
    cx.done(objv, None)
}

fn pan(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    if objc != 2 && objc != 3 {
        return err(wrong_args(objv, 0, "option ?arg ...?"));
    }
    if get_index(
        arg(objv, 1),
        &["here", "left", "right", "up", "down", "center", "follow"],
        "option",
        false,
    )
    .is_err()
    {
        get_position(arg(objv, 1), cx.e.cursor).map_err(Some)?;
    }
    if objc == 3 {
        let _ = get_double(arg(objv, 2));
    }
    cx.e.refresh();
    cx.done(objv, None)
}

fn here(cx: &mut Cx, objv: &[String]) -> Res {
    if objv.len() != 1 {
        return err(wrong_args(objv, 0, "(no arguments)"));
    }
    let p = cx.e.cursor;
    cx.done(objv, Some(format!("{} {}", p.x, p.y)))
}

fn spice(_cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    if objc == 1 || objc > 3 {
        return err(wrong_args(objv, 1, "option ?arg ...?"));
    }
    let idx = get_index(
        arg(objv, 1),
        &[
            "start", "send", "get", "break", "resume", "status", "flush", "exit", "run", "print",
        ],
        "option",
        false,
    )
    .map_err(Some)?;
    match idx {
        0 => err("unable to run ngspice: use simulate, which runs it through rSVsim"),
        4 | 8 => err("Spice process busy or nonexistant"),
        5 => ok("init"),
        _ => ok(""),
    }
}

fn simple(_cx: &mut Cx, _objv: &[String]) -> Res {
    err("simple: no window system")
}

// SPDX-License-Identifier: MIT
//! The command registry: every user action as a named command with its label, menu
//! path, default keys, parameters and whether it changes the document. The UI, the CLI
//! and MCP run commands through [`Engine::run`]; rxc-script maps the `xcircuit::` Tcl
//! syntax onto the same engine operations.

use crate::{EResult, Engine, Handle, Undo};
use rxc_model::params::ExprEval;
use rxc_model::*;

/// A command argument value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Point(Point),
    Points(Vec<Point>),
    Handles(Vec<Handle>),
}

impl Value {
    fn int(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            Value::Float(f) if f.is_finite() => Some(*f as i64),
            _ => None,
        }
    }
    fn float(&self) -> Option<f64> {
        match self {
            Value::Int(i) => Some(*i as f64),
            Value::Float(f) if f.is_finite() => Some(*f),
            _ => None,
        }
    }
    fn point(&self) -> Option<Point> {
        match self {
            Value::Point(p) => Some(*p),
            _ => None,
        }
    }
    fn str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
}

/// Parameter kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamKind {
    Int,
    Float,
    Str,
    Point,
    Points,
    Handles,
}

/// A command parameter.
#[derive(Clone, Copy, Debug)]
pub struct ParamSpec {
    pub name: &'static str,
    pub kind: ParamKind,
    pub optional: bool,
}

/// Named arguments of a command.
#[derive(Clone, Debug, Default)]
pub struct Args(pub Vec<(String, Value)>);

impl Args {
    pub fn new() -> Args {
        Args(Vec::new())
    }
    pub fn with(mut self, k: &str, v: Value) -> Args {
        self.0.push((k.to_string(), v));
        self
    }
    pub fn get(&self, k: &str) -> &Value {
        self.0
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v)
            .unwrap_or(&Value::None)
    }
}

type RunFn = fn(&mut Engine, &Args, &mut dyn ExprEval) -> EResult<Value>;

/// A command description.
pub struct CommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub menu: &'static str,
    pub keys: &'static [&'static str],
    pub params: &'static [ParamSpec],
    pub mutates: bool,
    pub run: RunFn,
}

const fn p(name: &'static str, kind: ParamKind) -> ParamSpec {
    ParamSpec {
        name,
        kind,
        optional: false,
    }
}
const fn o(name: &'static str, kind: ParamKind) -> ParamSpec {
    ParamSpec {
        name,
        kind,
        optional: true,
    }
}

use ParamKind as K;

fn req_point(a: &Args, k: &str) -> EResult<Point> {
    a.get(k)
        .point()
        .ok_or_else(|| format!("missing point argument \"{k}\""))
}

fn with_selection(e: &mut Engine, a: &Args) -> EResult<()> {
    if let Value::Handles(hs) = a.get("elements") {
        let mut idx = Vec::new();
        for h in hs {
            idx.push(
                e.part_number(*h, crate::ALL_TYPES)
                    .map_err(|_| "No such element exists.".to_string())?,
            );
        }
        e.set_selection(idx);
    }
    Ok(())
}

fn handles(hs: Vec<Handle>) -> Value {
    Value::Handles(hs)
}

/// All commands.
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "page.goto",
        label: "Go To Page",
        menu: "Window/Goto Page",
        keys: &["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
        params: &[p("page", K::Int)],
        mutates: false,
        run: |e, a, _| {
            let n = a
                .get("page")
                .int()
                .filter(|&n| (1..=255).contains(&n))
                .ok_or("Illegal page number")?;
            e.new_page(n as usize - 1)?;
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "page.make",
        label: "Add New Page",
        menu: "Window/Add New Page",
        keys: &[],
        params: &[o("name", K::Str)],
        mutates: true,
        run: |e, a, _| {
            e.new_page(255)?;
            if let Some(n) = a.get("name").str() {
                let p = e.doc.page;
                e.rename_page(p, n);
            }
            Ok(Value::Int(e.doc.page as i64 + 1))
        },
    },
    CommandSpec {
        id: "file.load",
        label: "Read Xcircuit File",
        menu: "File/Read Xcircuit File",
        keys: &[],
        params: &[p("filename", K::Str)],
        mutates: true,
        run: |e, a, ev| {
            let f = a
                .get("filename")
                .str()
                .ok_or("missing filename")?
                .to_string();
            e.load_file(&f, ev)?;
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "file.save",
        label: "Write Xcircuit PS",
        menu: "File/Write Xcircuit PS",
        keys: &["W"],
        params: &[p("filename", K::Str)],
        mutates: false,
        run: |e, a, ev| {
            let f = a
                .get("filename")
                .str()
                .ok_or("missing filename")?
                .to_string();
            let p = e.doc.page;
            e.save_page(p, &f, ev)?;
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "library.load",
        label: "Load Library",
        menu: "File/Load Dependencies",
        keys: &[],
        params: &[p("filename", K::Str), o("library", K::Int)],
        mutates: true,
        run: |e, a, ev| {
            let f = a
                .get("filename")
                .str()
                .ok_or("missing filename")?
                .to_string();
            let l = a
                .get("library")
                .int()
                .map(|v| v as usize)
                .unwrap_or_else(|| e.doc.userlib());
            if e.load_library(l, &f, ev) {
                Ok(Value::None)
            } else {
                Err("Error loading library.\n".into())
            }
        },
    },
    CommandSpec {
        id: "library.make",
        label: "Add New Library",
        menu: "Window/Library Directory",
        keys: &[],
        params: &[o("name", K::Str)],
        mutates: true,
        run: |e, a, _| {
            let l = e.create_library(a.get("name").str());
            if let Some(n) = a.get("name").str() {
                e.rename_library(l, n);
            }
            Ok(Value::Int(l as i64 + 1))
        },
    },
    CommandSpec {
        id: "polygon.make",
        label: "Box / Wire",
        menu: "Edit/Make Box",
        keys: &["b", "w"],
        params: &[p("points", K::Points), o("closed", K::Int)],
        mutates: true,
        run: |e, a, ev| {
            let Value::Points(pts) = a.get("points") else {
                return Err("missing points".into());
            };
            if pts.len() < 2 {
                return Err("A polygon needs 2 or more points".into());
            }
            let mut el = e.new_polygon(pts.clone());
            if a.get("closed").int() != Some(1) {
                if let Kind::Polygon(p) = &mut el.kind {
                    p.style |= UNCLOSED;
                }
            }
            Ok(handles(vec![e.add_to_top(el, ev)?]))
        },
    },
    CommandSpec {
        id: "arc.make",
        label: "Arc",
        menu: "Edit/Make Arc",
        keys: &["a"],
        params: &[
            p("center", K::Point),
            p("radius", K::Int),
            o("minor", K::Int),
            o("angle1", K::Float),
            o("angle2", K::Float),
        ],
        mutates: true,
        run: |e, a, ev| {
            let c = req_point(a, "center")?;
            let r = a.get("radius").int().ok_or("missing radius")?;
            let mut el = e.new_arc(rxc_geom::to_short(r as f64), c);
            if let Kind::Arc(arc) = &mut el.kind {
                if let Some(m) = a.get("minor").int() {
                    arc.yaxis = rxc_geom::to_short(m as f64);
                }
                if let (Some(a1), Some(a2)) = (a.get("angle1").float(), a.get("angle2").float()) {
                    arc.angle1 = a1 as f32;
                    arc.angle2 = a2 as f32;
                }
                arc.calc();
            }
            Ok(handles(vec![e.add_to_top(el, ev)?]))
        },
    },
    CommandSpec {
        id: "spline.make",
        label: "Spline",
        menu: "Edit/Make Spline",
        keys: &["s"],
        params: &[p("points", K::Points)],
        mutates: true,
        run: |e, a, ev| {
            let Value::Points(pts) = a.get("points") else {
                return Err("missing points".into());
            };
            let c: [Point; 4] = match pts.as_slice() {
                [a, b, c, d] => [*a, *b, *c, *d],
                _ => return Err("A spline needs 4 control points".into()),
            };
            let el = e.new_spline(c);
            Ok(handles(vec![e.add_to_top(el, ev)?]))
        },
    },
    CommandSpec {
        id: "label.make",
        label: "Text",
        menu: "Edit/Make Text",
        keys: &["t", "T", "G", "I"],
        params: &[p("text", K::Str), p("position", K::Point), o("pin", K::Int)],
        mutates: true,
        run: |e, a, ev| {
            let t = a.get("text").str().ok_or("missing text")?;
            let pos = req_point(a, "position")?;
            let pin = a.get("pin").int().unwrap_or(0).clamp(0, 3) as u8;
            let el = e.new_label(vec![StringPart::Text(t.as_bytes().to_vec())], pin, pos);
            Ok(handles(vec![e.add_to_top(el, ev)?]))
        },
    },
    CommandSpec {
        id: "instance.make",
        label: "Place Object",
        menu: "Edit/Place Object",
        keys: &[],
        params: &[p("object", K::Str), p("position", K::Point)],
        mutates: true,
        run: |e, a, ev| {
            let n = a.get("object").str().ok_or("missing object name")?;
            let pos = req_point(a, "position")?;
            let (_, src) = e
                .name_to_object(n)
                .ok_or_else(|| format!("no such object {n}"))?;
            let el = e.new_instance(&src, pos);
            Ok(handles(vec![e.add_to_top(el, ev)?]))
        },
    },
    CommandSpec {
        id: "select",
        label: "Select",
        menu: "Edit/Select",
        keys: &["Button2"],
        params: &[p("elements", K::Handles)],
        mutates: false,
        run: |e, a, _| {
            with_selection(e, a)?;
            Ok(Value::Int(e.sel.len() as i64))
        },
    },
    CommandSpec {
        id: "deselect",
        label: "Unselect",
        menu: "Edit/Unselect",
        keys: &["x"],
        params: &[],
        mutates: false,
        run: |e, _, _| {
            e.unselect_all();
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "delete",
        label: "Delete",
        menu: "Edit/Delete",
        keys: &["Delete", "d"],
        params: &[o("elements", K::Handles)],
        mutates: true,
        run: |e, a, ev| {
            with_selection(e, a)?;
            e.delete_command(ev);
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "copy",
        label: "Copy",
        menu: "Edit/Copy",
        keys: &["c"],
        params: &[o("elements", K::Handles), p("offset", K::Point)],
        mutates: true,
        run: |e, a, ev| {
            with_selection(e, a)?;
            if e.sel.is_empty() {
                return Err("Error in copy:  nothing selected.".into());
            }
            let d = req_point(a, "offset")?;
            let hs = e.copy_selection(ev);
            e.move_selection(d.x, d.y);
            e.calcbbox_top(ev);
            Ok(handles(hs))
        },
    },
    CommandSpec {
        id: "move",
        label: "Move",
        menu: "Edit/Move",
        keys: &["Hold_Button1"],
        params: &[o("elements", K::Handles), p("offset", K::Point)],
        mutates: true,
        run: |e, a, ev| {
            with_selection(e, a)?;
            if e.sel.is_empty() {
                return Err("Error in move setup:  nothing selected.".into());
            }
            let d = req_point(a, "offset")?;
            e.move_selection(d.x, d.y);
            e.calcbbox_top(ev);
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "rotate",
        label: "Rotate",
        menu: "Edit/Rotate",
        keys: &["r", "R", "o", "O"],
        params: &[
            o("elements", K::Handles),
            p("angle", K::Float),
            o("center", K::Point),
        ],
        mutates: true,
        run: |e, a, ev| {
            with_selection(e, a)?;
            let ang = a.get("angle").float().ok_or("missing angle")?;
            let c = a.get("center").point().unwrap_or(e.cursor);
            e.rotate_selection(ang as f32, c, ev);
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "flip.horizontal",
        label: "Flip Horizontal",
        menu: "Edit/Flip Horizontal",
        keys: &["f"],
        params: &[o("elements", K::Handles), o("center", K::Point)],
        mutates: true,
        run: |e, a, ev| {
            with_selection(e, a)?;
            let c = a.get("center").point().unwrap_or(e.cursor);
            e.flip_selection(true, c, ev);
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "flip.vertical",
        label: "Flip Vertical",
        menu: "Edit/Flip Vertical",
        keys: &["F"],
        params: &[o("elements", K::Handles), o("center", K::Point)],
        mutates: true,
        run: |e, a, ev| {
            with_selection(e, a)?;
            let c = a.get("center").point().unwrap_or(e.cursor);
            e.flip_selection(false, c, ev);
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "join",
        label: "Join",
        menu: "Edit/Join",
        keys: &["j"],
        params: &[o("elements", K::Handles)],
        mutates: true,
        run: |e, a, ev| {
            with_selection(e, a)?;
            Ok(e.join_selection(ev)
                .map(|h| handles(vec![h]))
                .unwrap_or(Value::None))
        },
    },
    CommandSpec {
        id: "unjoin",
        label: "Unjoin",
        menu: "Edit/Unjoin",
        keys: &["J"],
        params: &[o("elements", K::Handles)],
        mutates: true,
        run: |e, a, ev| {
            with_selection(e, a)?;
            e.unjoin_selection(ev);
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "raise",
        label: "Raise",
        menu: "Edit/Raise",
        keys: &[],
        params: &[o("elements", K::Handles)],
        mutates: true,
        run: |e, a, _| {
            with_selection(e, a)?;
            e.raise_selection();
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "lower",
        label: "Lower",
        menu: "Edit/Lower",
        keys: &[],
        params: &[o("elements", K::Handles)],
        mutates: true,
        run: |e, a, _| {
            with_selection(e, a)?;
            e.lower_selection();
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "color.set",
        label: "Color",
        menu: "Elements/Color",
        keys: &[],
        params: &[o("elements", K::Handles), p("color", K::Int)],
        mutates: true,
        run: |e, a, _| {
            with_selection(e, a)?;
            let c = a.get("color").int().ok_or("missing color")?;
            if c < DEFAULTCOLOR as i64 || c >= e.doc.colors.len() as i64 {
                return Err("Color index out of range".into());
            }
            e.set_color(c as i32);
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "linewidth.set",
        label: "Linewidth",
        menu: "Elements/Border/Linewidth",
        keys: &[],
        params: &[o("elements", K::Handles), p("width", K::Float)],
        mutates: true,
        run: |e, a, _| {
            with_selection(e, a)?;
            let w = a.get("width").float().ok_or("missing width")?;
            e.set_line_width(w as f32);
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "push",
        label: "Push Selected",
        menu: "Edit/Push Selected",
        keys: &["greater"],
        params: &[o("elements", K::Handles)],
        mutates: false,
        run: |e, a, ev| {
            with_selection(e, a)?;
            e.push(ev)?;
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "pop",
        label: "Pop Hierarchy",
        menu: "Edit/Pop Hierarchy",
        keys: &["less"],
        params: &[],
        mutates: false,
        run: |e, _, _| {
            e.pop();
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "object.make",
        label: "Make User Object",
        menu: "Edit/Make User Object",
        keys: &["m", "M"],
        params: &[p("name", K::Str), o("elements", K::Handles)],
        mutates: true,
        run: |e, a, ev| {
            with_selection(e, a)?;
            let n = a.get("name").str().ok_or("missing name")?.to_string();
            match e.make_object(None, &n, false, ev)? {
                Some(h) => Ok(handles(vec![h])),
                None => Err("Cannot create empty object.  Use \"-force\" option.".into()),
            }
        },
    },
    CommandSpec {
        id: "symbol.swap",
        label: "Go To Symbol/Schematic",
        menu: "Netlist/Go To Symbol",
        keys: &["slash"],
        params: &[],
        mutates: false,
        run: |e, _, ev| {
            e.swapschem(false, None, None, ev);
            Ok(Value::None)
        },
    },
    CommandSpec {
        id: "undo",
        label: "Undo",
        menu: "Edit/Undo",
        keys: &["u"],
        params: &[],
        mutates: false,
        run: |e, _, _| Ok(Value::Bool(e.undo())),
    },
    CommandSpec {
        id: "redo",
        label: "Redo",
        menu: "Edit/Redo",
        keys: &["U"],
        params: &[],
        mutates: false,
        run: |e, _, _| Ok(Value::Bool(e.redo())),
    },
    CommandSpec {
        id: "netlist.write",
        label: "Write Netlist",
        menu: "Netlist/Write SPICE",
        keys: &[],
        params: &[p("format", K::Str), o("extension", K::Str)],
        mutates: false,
        run: |e, a, ev| {
            let f = a.get("format").str().ok_or("missing format")?.to_string();
            let x = a
                .get("extension")
                .str()
                .map(str::to_string)
                .unwrap_or_else(|| f.clone());
            let (name, bytes) = e.netlist(&f, &x, ev)?;
            std::fs::write(&name, bytes)
                .map_err(|err| format!("Could not open file {name} for writing: {err}"))?;
            Ok(Value::Str(name))
        },
    },
];

impl Engine {
    /// The command with this id.
    pub fn command(id: &str) -> Option<&'static CommandSpec> {
        COMMANDS.iter().find(|c| c.id == id)
    }

    /// Run a command atomically; commands that change the document are undoable.
    pub fn run(&mut self, id: &str, args: &Args, ev: &mut dyn ExprEval) -> EResult<Value> {
        let c = Engine::command(id).ok_or_else(|| format!("unknown command \"{id}\""))?;
        for p in c.params {
            if !p.optional && *args.get(p.name) == Value::None {
                return Err(format!("command \"{id}\": missing argument \"{}\"", p.name));
            }
        }
        let undo = if c.mutates { Undo::Record } else { Undo::Skip };
        self.atomic(c.label, undo, |e| (c.run)(e, args, ev))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;
    use rxc_model::params::NoEval;

    fn parts(e: &mut Engine) -> usize {
        let o = e.top_obj().unwrap();
        e.doc.obj(o).unwrap().parts.len()
    }

    #[test]
    fn registry_is_consistent() {
        let mut ids: Vec<&str> = COMMANDS.iter().map(|c| c.id).collect();
        ids.sort_unstable();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n, "duplicate command ids");
        for c in COMMANDS {
            assert!(!c.label.is_empty() && !c.menu.is_empty());
        }
    }

    #[test]
    fn every_command_runs() {
        let mut e = engine();
        let pts = Value::Points(vec![Point::new(0, 0), Point::new(10, 0)]);
        let r = e
            .run(
                "polygon.make",
                &Args::new().with("points", pts),
                &mut NoEval,
            )
            .unwrap();
        let Value::Handles(h) = r else { panic!() };
        assert_eq!(parts(&mut e), 13);
        let el = Value::Handles(h.clone());
        e.run(
            "move",
            &Args::new()
                .with("elements", el.clone())
                .with("offset", Value::Point(Point::new(5, 5))),
            &mut NoEval,
        )
        .unwrap();
        e.run(
            "copy",
            &Args::new()
                .with("elements", el.clone())
                .with("offset", Value::Point(Point::new(5, 5))),
            &mut NoEval,
        )
        .unwrap();
        assert_eq!(parts(&mut e), 14);
        e.run(
            "rotate",
            &Args::new()
                .with("elements", el.clone())
                .with("angle", Value::Float(90.0)),
            &mut NoEval,
        )
        .unwrap();
        e.run(
            "flip.horizontal",
            &Args::new().with("elements", el.clone()),
            &mut NoEval,
        )
        .unwrap();
        e.run(
            "flip.vertical",
            &Args::new().with("elements", el.clone()),
            &mut NoEval,
        )
        .unwrap();
        e.run(
            "color.set",
            &Args::new()
                .with("elements", el.clone())
                .with("color", Value::Int(1)),
            &mut NoEval,
        )
        .unwrap();
        e.run(
            "linewidth.set",
            &Args::new()
                .with("elements", el.clone())
                .with("width", Value::Float(2.0)),
            &mut NoEval,
        )
        .unwrap();
        e.run(
            "raise",
            &Args::new().with("elements", el.clone()),
            &mut NoEval,
        )
        .unwrap();
        e.run(
            "lower",
            &Args::new().with("elements", el.clone()),
            &mut NoEval,
        )
        .unwrap();
        e.run(
            "select",
            &Args::new().with("elements", el.clone()),
            &mut NoEval,
        )
        .unwrap();
        e.run("deselect", &Args::new(), &mut NoEval).unwrap();
        e.run(
            "delete",
            &Args::new().with("elements", el.clone()),
            &mut NoEval,
        )
        .unwrap();
        assert_eq!(parts(&mut e), 13);
        e.run("undo", &Args::new(), &mut NoEval).unwrap();
        assert_eq!(parts(&mut e), 14);
        e.run("redo", &Args::new(), &mut NoEval).unwrap();
        assert_eq!(parts(&mut e), 13);
        let c = Value::Point(Point::new(0, 0));
        e.run(
            "arc.make",
            &Args::new()
                .with("center", c.clone())
                .with("radius", Value::Int(50)),
            &mut NoEval,
        )
        .unwrap();
        let sp = Value::Points(vec![
            Point::new(0, 0),
            Point::new(1, 1),
            Point::new(2, 1),
            Point::new(3, 0),
        ]);
        e.run("spline.make", &Args::new().with("points", sp), &mut NoEval)
            .unwrap();
        e.run(
            "label.make",
            &Args::new()
                .with("text", Value::Str("x".into()))
                .with("position", c.clone()),
            &mut NoEval,
        )
        .unwrap();
        let r = e
            .run(
                "instance.make",
                &Args::new()
                    .with("object", Value::Str("analog::capacitor".into()))
                    .with("position", c),
                &mut NoEval,
            )
            .unwrap();
        let Value::Handles(ih) = r else { panic!() };
        e.run(
            "push",
            &Args::new().with("elements", Value::Handles(ih.clone())),
            &mut NoEval,
        )
        .unwrap();
        e.run("pop", &Args::new(), &mut NoEval).unwrap();
        e.run(
            "object.make",
            &Args::new()
                .with("name", Value::Str("newobj".into()))
                .with("elements", Value::Handles(ih)),
            &mut NoEval,
        )
        .unwrap();
        e.run("symbol.swap", &Args::new(), &mut NoEval).unwrap();
        e.run("symbol.swap", &Args::new(), &mut NoEval).unwrap();
        e.run(
            "page.make",
            &Args::new().with("name", Value::Str("p".into())),
            &mut NoEval,
        )
        .unwrap();
        e.run(
            "page.goto",
            &Args::new().with("page", Value::Int(1)),
            &mut NoEval,
        )
        .unwrap();
        e.run(
            "library.make",
            &Args::new().with("name", Value::Str("lib".into())),
            &mut NoEval,
        )
        .unwrap();
        assert!(e
            .run(
                "library.load",
                &Args::new().with("filename", Value::Str("/nonexistent.lps".into())),
                &mut NoEval
            )
            .is_err());
        let a = Value::Points(vec![Point::new(100, 0), Point::new(110, 0)]);
        let b = Value::Points(vec![Point::new(110, 0), Point::new(110, 10)]);
        let Value::Handles(ha) = e
            .run("polygon.make", &Args::new().with("points", a), &mut NoEval)
            .unwrap()
        else {
            panic!()
        };
        let Value::Handles(hb) = e
            .run("polygon.make", &Args::new().with("points", b), &mut NoEval)
            .unwrap()
        else {
            panic!()
        };
        let both = Value::Handles(ha.into_iter().chain(hb).collect());
        assert!(matches!(
            e.run("join", &Args::new().with("elements", both), &mut NoEval)
                .unwrap(),
            Value::Handles(_)
        ));
        e.run("unjoin", &Args::new(), &mut NoEval).unwrap();
        assert!(e.run("nosuch", &Args::new(), &mut NoEval).is_err());
        assert!(e.run("move", &Args::new(), &mut NoEval).is_err());
    }

    #[test]
    fn file_commands() {
        let dir = std::env::temp_dir().join(format!("rxc_engine_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut e = engine();
        let f = dir.join("out.ps").to_string_lossy().into_owned();
        e.run(
            "file.save",
            &Args::new().with("filename", Value::Str(f.clone())),
            &mut NoEval,
        )
        .unwrap();
        let mut e2 = Engine::new(env());
        e2.run(
            "file.load",
            &Args::new().with("filename", Value::Str(f)),
            &mut NoEval,
        )
        .unwrap();
        let o = e2.top_obj().unwrap();
        assert_eq!(e2.doc.name(o), "inv");
        let cwd = std::env::current_dir().unwrap();
        let _ = cwd;
    }
}

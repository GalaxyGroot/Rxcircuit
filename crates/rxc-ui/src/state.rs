// SPDX-License-Identifier: MIT
//! Read-only views of the document for the window: what the Tk wrapper keeps in its
//! `XCWinOps` variables (popup menu marks), the unsaved-changes count of `quitcheck`, the
//! parameter list of the parameter manager, the window title, and the decorations drawn
//! on top of the drawing (text cursor, highlighted nets in sub-objects).

use crate::core::Core;
use rxc_engine::{InstRef, ALL_TYPES};
use rxc_geom::Matrix;
use rxc_model::params::{find_param, ParamCtx};
use rxc_model::*;
use rxc_script::InterpEval;

/// The element style and color the popup menus mark (`setoptionmenu`): those of the
/// first selected element with a style, or the defaults when nothing is selected.
#[derive(Clone, Debug, PartialEq)]
pub struct StyleState {
    pub style: u16,
    /// Color index, or `DEFAULTCOLOR` (inherit).
    pub color: i32,
    /// Parameter types (`P_*`) parameterized in the first selected element.
    pub params: Vec<u8>,
    /// Element type code of the first selected element (0: nothing selected).
    pub elemtype: u16,
}

impl StyleState {
    /// The fill-menu value (`setallstylemarks`): 0 unfilled, 12..100.
    pub fn fill_amount(&self) -> u8 {
        if self.style & FILLED == 0 {
            return 0;
        }
        let f = (12.5 * (1 + ((self.style & FILLSOLID) >> 5)) as f32) as u8;
        f.min(100)
    }

    /// The border-menu line style: "solid", "dashed", "dotted" or "unbordered".
    pub fn line_style(&self) -> &'static str {
        match self.style & (DASHED | DOTTED | NOBORDER) {
            DASHED => "dashed",
            DOTTED => "dotted",
            NOBORDER => "unbordered",
            _ => "solid",
        }
    }
}

/// The parameter types the element type can have (`param_select`), indexed by `P_*`.
pub const PARAM_SELECT: [u16; 16] = [
    ALL_TYPES,
    LABEL,
    POLYGON | SPLINE | LABEL | OBJINST | ARC,
    POLYGON | SPLINE | LABEL | OBJINST | ARC,
    POLYGON | SPLINE | ARC | PATH,
    LABEL,
    ARC,
    ARC,
    ARC,
    ARC,
    LABEL | OBJINST,
    LABEL | OBJINST,
    POLYGON | SPLINE | ARC | PATH,
    ALL_TYPES,
    ALL_TYPES,
    POLYGON | SPLINE | LABEL | OBJINST | ARC,
];

/// Parameter type names (`param_types`), indexed by `P_*`.
pub const PARAM_TYPES: [&str; 16] = [
    "numeric",
    "substring",
    "x position",
    "y position",
    "style",
    "anchoring",
    "start angle",
    "end angle",
    "radius",
    "minor axis",
    "rotation",
    "scale",
    "linewidth",
    "color",
    "expression",
    "position",
];

/// A polyline in canvas points.
pub type Polyline = Vec<(f32, f32)>;

/// One row of the parameter manager.
#[derive(Clone, Debug, PartialEq)]
pub struct ParamRow {
    pub key: String,
    /// Type name (`parameter type`).
    pub kind: String,
    /// The value in effect (the instance's value, or the default).
    pub value: String,
    /// The object's default value.
    pub default: String,
    /// The value is the instance's own (not the default).
    pub instance_value: bool,
    /// The value as entered (expressions: the source).
    pub verbatim: String,
}

/// Whose parameters the manager shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParamList {
    /// "Parameters of <object>".
    pub object: String,
    /// The values are those of a selected instance (commands take `-forward`).
    pub forward: bool,
    pub rows: Vec<ParamRow>,
}

/// `xcircuit::printstring`: the text of a label string (half and quarter spaces as
/// spaces, other controls dropped).
pub fn printstring(parts: &[StringPart]) -> String {
    let mut s = String::new();
    for p in parts {
        match p {
            StringPart::Text(t) => s.extend(t.iter().map(|&b| b as char)),
            StringPart::HalfSpace | StringPart::QtrSpace => s.push(' '),
            _ => {}
        }
    }
    s
}

/// `xcircuit::printanchor`
pub fn printanchor(anchor: i32) -> String {
    let h = match anchor & 3 {
        1 => "center",
        3 => "right",
        _ => "left",
    };
    let v = match anchor & 12 {
        4 => "middle",
        12 => "top",
        _ => "bottom",
    };
    format!("{h} {v}")
}

fn value_text(p: &OParam) -> String {
    match &p.value {
        ParamValue::Int(i) if p.which == P_ANCHOR => printanchor(*i),
        ParamValue::Int(i) => i.to_string(),
        ParamValue::Float(f) => format!("{f}"),
        ParamValue::String(s) => printstring(s),
        ParamValue::Expr(e) => e.clone(),
    }
}

/// The string a parameter value is entered as (`parameter set`): the label text for
/// strings, the source for expressions.
fn verbatim_text(p: &OParam) -> String {
    match &p.value {
        ParamValue::String(s) => printstring(s),
        _ => value_text(p),
    }
}

/// Changes of an object and the objects it uses (`getchanges`).
fn getchanges(doc: &Doc, obj: ObjId, depth: usize) -> u32 {
    let Some(o) = doc.obj(obj) else { return 0 };
    let mut n = o.changes as u32;
    if depth > 64 {
        return n;
    }
    for e in &o.parts {
        if let Kind::Instance(i) = &e.kind {
            n = n.saturating_add(getchanges(doc, i.thisobject, depth + 1));
        }
    }
    n
}

impl Core {
    /// What the popup menus mark (`setoptionmenu`).
    pub fn style_state(&self) -> StyleState {
        let Ok(mut e) = self.script.engine.try_borrow_mut() else {
            return StyleState {
                style: 0,
                color: DEFAULTCOLOR,
                params: Vec::new(),
                elemtype: 0,
            };
        };
        let mut st = StyleState {
            style: e.settings.style,
            color: e.settings.color,
            params: Vec::new(),
            elemtype: 0,
        };
        let sel = e.sel.clone();
        let objparams = e
            .sel_obj()
            .and_then(|o| e.doc.obj(o))
            .map(|o| o.params.clone())
            .unwrap_or_default();
        let mut first = true;
        for i in sel {
            let Some(el) = e.top_part(i).cloned() else {
                continue;
            };
            if first {
                first = false;
                st.color = el.color;
                st.elemtype = el.type_code();
                for ep in &el.passed {
                    if let Some(op) = objparams.iter().find(|p| p.key == ep.key) {
                        st.params.push(op.which);
                    }
                }
            }
            if let Some(s) = el.style() {
                if el.type_code() != OBJINST {
                    st.style = s;
                    break;
                }
            }
            if el.type_code() == LABEL {
                break;
            }
        }
        st
    }

    /// The parameter list of the parameter manager (`xcircuit::updateparams`): the
    /// selected instance's parameters (its values and the object's defaults), or those
    /// of the current object.
    pub fn param_list(&self) -> ParamList {
        let Ok(mut e) = self.script.engine.try_borrow_mut() else {
            return ParamList::default();
        };
        let sel = e.sel.clone();
        let mut inst: Option<Instance> = None;
        for i in sel {
            if let Some(Kind::Instance(x)) = e.top_part(i).map(|p| p.kind.clone()) {
                inst = Some(x);
                break;
            }
        }
        let forward = inst.is_some();
        let (obj, inst) = match inst {
            Some(i) => (Some(i.thisobject), Some(i)),
            None => {
                let t = e.top;
                let inst = match t {
                    InstRef::Elem { .. } | InstRef::Lib { .. } => e.instance(t),
                    _ => None,
                };
                (e.top_obj(), inst)
            }
        };
        let Some(o) = obj.and_then(|o| e.doc.obj(o)) else {
            return ParamList::default();
        };
        let mut out = ParamList {
            object: o.name.clone(),
            forward,
            rows: Vec::new(),
        };
        for p in &o.params {
            let cur = match &inst {
                Some(i) => find_param(i, &o.params, &p.key).cloned(),
                None => None,
            };
            let own = inst
                .as_ref()
                .is_some_and(|i| i.params.iter().any(|q| q.key == p.key));
            let shown = cur.unwrap_or_else(|| p.clone());
            out.rows.push(ParamRow {
                key: p.key.clone(),
                kind: PARAM_TYPES
                    .get(p.which as usize)
                    .copied()
                    .unwrap_or("")
                    .to_string(),
                value: value_text(&shown),
                default: value_text(p),
                instance_value: own,
                verbatim: verbatim_text(&shown),
            });
        }
        out
    }

    /// Unsaved changes (`countchanges`): the names of the pages with changes, then the
    /// files of the technologies with changes.
    pub fn unsaved(&self) -> Vec<String> {
        let Ok(mut e) = self.script.engine.try_borrow_mut() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for pg in &e.doc.pages {
            let Some(o) = pg.pageinst.as_ref().map(|i| i.thisobject) else {
                continue;
            };
            if getchanges(&e.doc, o, 0) > 0 {
                out.push(e.doc.name(o).to_string());
            }
        }
        e.tech_set_changes(None);
        for t in &e.doc.technologies {
            if t.flags & TECH_CHANGED != 0 {
                out.push(match &t.filename {
                    Some(f) if !f.is_empty() => f.clone(),
                    _ => format!("technology \"{}\"", t.technology),
                });
            }
        }
        out
    }

    /// Unsaved changes of page `page` (0-based) and the objects on it.
    pub fn page_changes(&self, page: usize) -> u32 {
        let Ok(e) = self.script.engine.try_borrow() else {
            return 0;
        };
        e.doc
            .pages
            .get(page)
            .and_then(|p| p.pageinst.as_ref())
            .map(|i| getchanges(&e.doc, i.thisobject, 0))
            .unwrap_or(0)
    }

    /// The current page (0-based).
    pub fn current_page(&self) -> usize {
        self.script
            .engine
            .try_borrow()
            .map(|e| e.doc.page)
            .unwrap_or(0)
    }

    /// The window title: the program, the current page's file (or name) and a "*" when
    /// it has unsaved changes.
    pub fn title(&self) -> String {
        let page = self.current_page();
        let changed = self.page_changes(page) > 0;
        let Ok(e) = self.script.engine.try_borrow() else {
            return "Rxcircuit".into();
        };
        let Some(pg) = e.doc.pages.get(page) else {
            return "Rxcircuit".into();
        };
        let name = match pg.filename.as_deref() {
            Some(f) if !f.is_empty() => std::path::Path::new(f)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| f.to_string()),
            _ => pg
                .pageinst
                .as_ref()
                .map(|i| e.doc.name(i.thisobject).to_string())
                .unwrap_or_default(),
        };
        format!(
            "Rxcircuit: {name}{} (page {})",
            if changed { " *" } else { "" },
            page + 1
        )
    }

    /// The text cursor while a label is typed or edited (`UDrawTLine`): two canvas
    /// points (egui points, y down) of the cursor line.
    pub fn text_cursor(&mut self) -> Option<[(f32, f32); 2]> {
        let tc = self.preview.text_cursor?;
        let v = self.view;
        let h = self.canvas.1;
        // the engine's line (`UDrawTextLine`, with justification padding) when it has one
        if let Some(l) = tc.line {
            return Some(self.user_line(l));
        }
        let m = rxc_render::view_matrix(v.scale as f32, v.x0 as f32, v.y0 as f32, h as f32);
        let rxc_script::Script { interp, engine, .. } = &mut self.script;
        let mut e = engine.try_borrow_mut().ok()?;
        let obj = e.top_obj()?;
        let o = e.doc.obj(obj)?;
        let label = match o.parts.get(tc.label).map(|p| &p.kind) {
            Some(Kind::Label(l)) => l.clone(),
            _ => return None,
        };
        let params = o.params.clone();
        let ctx = ParamCtx {
            objparams: &params,
            inst: None,
        };
        let mut ev = InterpEval(interp);
        rxc_render::text_cursor_line(&e.doc, &label, &ctx, &mut ev, tc.pos, &m)
    }

    /// The other end of a text selection (`areawin->textend`), drawn like the cursor.
    pub fn text_selection_end(&self) -> Option<[(f32, f32); 2]> {
        let l = self.preview.text_cursor?.end_line?;
        Some(self.user_line(l))
    }

    /// A user-coordinate segment in canvas points.
    fn user_line(&self, l: [Point; 2]) -> [(f32, f32); 2] {
        let h = self.canvas.1;
        let c = |p: Point| {
            let (x, y) = self.view.to_canvas(p.x as f64, p.y as f64, h);
            (x as f32, y as f32)
        };
        [c(l[0]), c(l[1])]
    }

    /// Highlighted net parts inside sub-objects, as canvas polylines (the parts of the
    /// current object itself are recolored by [`Core::render`]); and the "X" marks of
    /// pins of symbols on the net, as canvas points.
    pub fn highlight_overlay(&mut self) -> (Vec<Polyline>, Vec<(f32, f32)>) {
        let v = self.view;
        let h = self.canvas.1;
        let view = rxc_render::view_matrix(v.scale as f32, v.x0 as f32, v.y0 as f32, h as f32);
        let Ok(mut e) = self.script.engine.try_borrow_mut() else {
            return (Vec::new(), Vec::new());
        };
        let Some(top) = e.top_obj() else {
            return (Vec::new(), Vec::new());
        };
        let mut lines = Vec::new();
        let mut marks = Vec::new();
        for hl in e.highlights.clone() {
            // the transformation from `hl.object` to the canvas through the path
            let mut m = view;
            let mut cur = top;
            let mut ok = true;
            for &k in &hl.path {
                match e.doc.obj(cur).and_then(|o| o.parts.get(k)).map(|p| &p.kind) {
                    Some(Kind::Instance(i)) => {
                        m.pre_mult(i.position, i.scale, i.rotation);
                        cur = i.thisobject;
                    }
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok || cur != hl.object {
                continue;
            }
            let Some(o) = e.doc.obj(hl.object) else {
                continue;
            };
            let t = |m: &Matrix, p: Point| {
                (
                    m.a * p.x as f32 + m.b * p.y as f32 + m.c,
                    m.d * p.x as f32 + m.e * p.y as f32 + m.f,
                )
            };
            if !hl.path.is_empty() {
                for &k in &hl.parts {
                    match o.parts.get(k).map(|p| &p.kind) {
                        Some(Kind::Polygon(p)) => {
                            let mut pts: Vec<(f32, f32)> =
                                p.points.iter().map(|q| t(&m, *q)).collect();
                            if p.style & UNCLOSED == 0 {
                                if let Some(f) = pts.first().copied() {
                                    pts.push(f);
                                }
                            }
                            lines.push(pts);
                        }
                        Some(Kind::Label(l)) => marks.push(t(&m, l.position)),
                        _ => {}
                    }
                }
            }
            for &k in &hl.marks {
                if let Some(Kind::Label(l)) = o.parts.get(k).map(|p| &p.kind) {
                    marks.push(t(&m, l.position));
                }
            }
        }
        lines.retain(|l| l.iter().all(|p| p.0.is_finite() && p.1.is_finite()));
        marks.retain(|p| p.0.is_finite() && p.1.is_finite());
        (lines, marks)
    }

    /// The keys bound to key-binding function `f` (`bindkey -func`), as menus show
    /// them; mouse buttons are left out.
    pub fn function_keys(&self, f: &str) -> Vec<String> {
        let func = rxc_engine::keys::string_to_func(f, None);
        if func < 0 {
            return Vec::new();
        }
        let list = self.bindings();
        let mut out: Vec<String> = Vec::new();
        for b in list.iter().rev() {
            // button bits are 0x1f00 in the modifier half
            if b.function != func || (b.keywstate >> 16) & 0x1f00 != 0 {
                continue;
            }
            let name = rxc_engine::keys::key_to_string(b.keywstate);
            // the dedicated Redo and Undo keys of old workstation keyboards: bound as
            // in XCircuit, but not listed (they read as the Undo and Redo commands)
            if name == "Redo" || name == "Undo" {
                continue;
            }
            let k = crate::menus::pretty_key(&name);
            if !out.contains(&k) {
                out.push(k);
            }
        }
        out
    }

    /// The engine's key bindings in effect: the C defaults (unless `bindkey override`
    /// was given or they are installed already) under the bindings made so far.
    pub fn bindings(&self) -> Vec<rxc_engine::keys::Binding> {
        let Ok(e) = self.script.engine.try_borrow() else {
            return Vec::new();
        };
        let mut list = Vec::new();
        if e.flags & rxc_engine::KEYOVERRIDE == 0 {
            list.extend(rxc_engine::keys::KeyBindings::defaults().list);
        }
        list.extend(e.keys.list.iter().cloned());
        list
    }

    /// The Text menu's font groups for the fonts loaded now, marked with the default
    /// font (what `label family|style|encoding` return).
    pub fn font_menus(&self) -> crate::menus::FontMenus {
        match self.script.engine.try_borrow() {
            Ok(e) => crate::menus::FontMenus::new(&e.doc.fonts, e.settings.psfont),
            Err(_) => crate::menus::FontMenus::default(),
        }
    }
}

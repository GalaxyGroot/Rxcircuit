// SPDX-License-Identifier: MIT
//! rxc-model (L1): the XCircuit document model.
//!
//! Ported from xcircuit src/xcircuit.h (types), src/files.c (initmem, reset),
//! src/parameter.c (match_param, make_new_eparam), src/xcircuit.c (color table).
//!
//! The C program links everything with pointers. Here objects live in an arena
//! (`Doc::objects`) and are referred to by [`ObjId`]; instances hold an `ObjId`.
//! Linked lists that the C code prepends to (an element's `passed` parameters) are
//! `Vec`s whose index 0 is the list head, so iteration order matches the C code.

pub use rxc_geom::{BBox, FPoint, Matrix, Point};

pub mod cfmt;
pub mod consts;
pub mod params;
pub mod path;
pub mod shared;
pub use consts::*;
pub use shared::Shared;

/// Index of an object in [`Doc::objects`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjId(pub usize);

/// One part of a label string (`stringpart`).
#[derive(Clone, Debug, PartialEq)]
pub enum StringPart {
    /// Text bytes as stored in the file (8-bit, font-encoded; not UTF-8).
    Text(Vec<u8>),
    Subscript,
    Superscript,
    NormalScript,
    Underline,
    Overline,
    NoLine,
    TabStop,
    TabForward,
    TabBackward,
    HalfSpace,
    QtrSpace,
    /// Line break; `flags != 0` marks an automatic break (not written).
    Return(i32),
    /// Font index into [`Doc::fonts`].
    Font(i32),
    Scale(f32),
    /// Color index into [`Doc::colors`], or `DEFAULTCOLOR`.
    Color(i32),
    MarginStop(i32),
    Kern(i16, i16),
    /// Start of a parameter substitution; data is the parameter key.
    ParamStart(String),
    ParamEnd,
}

impl StringPart {
    /// The C `type` code of this part.
    pub fn type_code(&self) -> u8 {
        match self {
            StringPart::Text(_) => TEXT_STRING,
            StringPart::Subscript => SUBSCRIPT,
            StringPart::Superscript => SUPERSCRIPT,
            StringPart::NormalScript => NORMALSCRIPT,
            StringPart::Underline => UNDERLINE,
            StringPart::Overline => OVERLINE,
            StringPart::NoLine => NOLINE,
            StringPart::TabStop => TABSTOP,
            StringPart::TabForward => TABFORWARD,
            StringPart::TabBackward => TABBACKWARD,
            StringPart::HalfSpace => HALFSPACE,
            StringPart::QtrSpace => QTRSPACE,
            StringPart::Return(_) => RETURN,
            StringPart::Font(_) => FONT_NAME,
            StringPart::Scale(_) => FONT_SCALE,
            StringPart::Color(_) => FONT_COLOR,
            StringPart::MarginStop(_) => MARGINSTOP,
            StringPart::Kern(..) => KERN,
            StringPart::ParamStart(_) => PARAM_START,
            StringPart::ParamEnd => PARAM_END,
        }
    }
}

/// Value of an object or instance parameter (`oparam.parameter`).
#[derive(Clone, Debug, PartialEq)]
pub enum ParamValue {
    Int(i32),
    Float(f32),
    String(Vec<StringPart>),
    /// Tcl expression source.
    Expr(String),
}

impl ParamValue {
    /// The C `type` code (`XC_INT`, `XC_FLOAT`, `XC_STRING`, `XC_EXPR`).
    pub fn type_code(&self) -> u8 {
        match self {
            ParamValue::Int(_) => XC_INT,
            ParamValue::Float(_) => XC_FLOAT,
            ParamValue::String(_) => XC_STRING,
            ParamValue::Expr(_) => XC_EXPR,
        }
    }
}

/// Object or instance parameter (`oparam`).
#[derive(Clone, Debug, PartialEq)]
pub struct OParam {
    pub key: String,
    /// What the parameter represents (`P_*`).
    pub which: u8,
    pub value: ParamValue,
}

/// Where an element parameter applies (`eparam.pdata`).
#[derive(Clone, Debug, PartialEq)]
pub enum EParamData {
    /// Point number in a polygon (-1 = all points, an offset).
    Point(i32),
    /// Path element and point number (`pathpt[0]`, `pathpt[1]`).
    PathPt(i16, i16),
    /// Indirect reference: the instance parameter key it feeds.
    RefKey(String),
}

/// Element parameter (`eparam`): a reference from an element field to an object parameter.
#[derive(Clone, Debug, PartialEq)]
pub struct EParam {
    pub key: String,
    pub flags: u8,
    pub pdata: EParamData,
}

impl EParam {
    /// `make_new_eparam`
    pub fn new(key: &str) -> EParam {
        EParam {
            key: key.to_string(),
            flags: 0,
            pdata: EParamData::Point(0),
        }
    }

    /// `pdata.pointno` as the C union reads it.
    pub fn pointno(&self) -> i32 {
        match &self.pdata {
            EParamData::Point(n) => *n,
            EParamData::PathPt(a, b) => (*a as u16 as i32) | ((*b as i32) << 16),
            EParamData::RefKey(_) => 0,
        }
    }

    /// `pdata.pathpt` as the C union reads it.
    pub fn pathpt(&self) -> (i16, i16) {
        match &self.pdata {
            EParamData::PathPt(a, b) => (*a, *b),
            EParamData::Point(n) => (*n as i16, (*n >> 16) as i16),
            EParamData::RefKey(_) => (0, 0),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Polygon {
    pub style: u16,
    pub width: f32,
    pub points: Vec<Point>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arc {
    pub style: u16,
    pub width: f32,
    /// x-axis radius; negative for a reversed arc.
    pub radius: i16,
    pub yaxis: i16,
    pub angle1: f32,
    pub angle2: f32,
    pub position: Point,
    /// Rendering points (`calcarc`).
    pub points: Vec<FPoint>,
}

impl Arc {
    pub fn calc(&mut self) {
        self.points = rxc_geom::calc_arc(
            self.position,
            self.radius,
            self.yaxis,
            self.angle1,
            self.angle2,
        );
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spline {
    pub style: u16,
    pub width: f32,
    pub ctrl: [Point; 4],
    /// Rendering points (`calcspline`).
    pub points: [FPoint; rxc_geom::INTSEGS],
}

impl Spline {
    pub fn calc(&mut self) {
        self.points = rxc_geom::calc_spline(&self.ctrl);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    pub style: u16,
    pub width: f32,
    /// Parts: polygons and splines (arcs are decomposed on read).
    pub parts: Vec<Element>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub position: Point,
    pub rotation: f32,
    pub scale: f32,
    pub anchor: u16,
    /// 0, `LOCAL`, `GLOBAL` or `INFO`.
    pub pin: u8,
    pub string: Vec<StringPart>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub style: u16,
    pub position: Point,
    pub rotation: f32,
    pub scale: f32,
    pub thisobject: ObjId,
    /// Parameter values for this instance (the C list order).
    pub params: Vec<OParam>,
    pub bbox: BBox,
    pub schembbox: Option<BBox>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Graphic {
    pub position: Point,
    pub rotation: f32,
    pub scale: f32,
    /// Index into [`Doc::images`].
    pub image: usize,
}

/// Element kinds.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Polygon(Polygon),
    Arc(Arc),
    Spline(Spline),
    Path(Path),
    Label(Label),
    Instance(Instance),
    Graphic(Graphic),
}

/// A drawing element: the common header (`generic`) plus the kind.
#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    /// Color index, or `DEFAULTCOLOR`.
    pub color: i32,
    /// Element parameters, index 0 = list head.
    pub passed: Vec<EParam>,
    /// Extra `type` bits (`REMOVE_TAG`, `NETLIST_INVALID`, `SELECT_HIDE`, `DRAW_HIDE`).
    pub flags: u16,
    pub kind: Kind,
}

impl Element {
    pub fn new(color: i32, kind: Kind) -> Element {
        Element {
            color,
            passed: Vec::new(),
            flags: 0,
            kind,
        }
    }

    /// The C element type code (`POLYGON`, `LABEL`, ...).
    pub fn type_code(&self) -> u16 {
        match self.kind {
            Kind::Polygon(_) => POLYGON,
            Kind::Arc(_) => ARC,
            Kind::Spline(_) => SPLINE,
            Kind::Path(_) => PATH,
            Kind::Label(_) => LABEL,
            Kind::Instance(_) => OBJINST,
            Kind::Graphic(_) => GRAPHIC,
        }
    }

    /// Style for kinds that have one (polygon, arc, spline, path, instance).
    pub fn style(&self) -> Option<u16> {
        match &self.kind {
            Kind::Polygon(p) => Some(p.style),
            Kind::Arc(a) => Some(a.style),
            Kind::Spline(s) => Some(s.style),
            Kind::Path(p) => Some(p.style),
            Kind::Instance(i) => Some(i.style),
            _ => None,
        }
    }

    pub fn as_label(&self) -> Option<&Label> {
        match &self.kind {
            Kind::Label(l) => Some(l),
            _ => None,
        }
    }

    pub fn as_instance(&self) -> Option<&Instance> {
        match &self.kind {
            Kind::Instance(i) => Some(i),
            _ => None,
        }
    }

    pub fn as_polygon(&self) -> Option<&Polygon> {
        match &self.kind {
            Kind::Polygon(p) => Some(p),
            _ => None,
        }
    }
}

/// An object: a library symbol, schematic, or the contents of a page (`object`).
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    /// Name, including the technology prefix ("analog::nmos", "::inv").
    pub name: String,
    pub changes: u16,
    pub hidden: bool,
    pub viewscale: f32,
    pub pcorner: Point,
    pub bbox: BBox,
    pub parts: Vec<Shared<Element>>,
    /// Parameters with default values (C list order).
    pub params: Vec<OParam>,
    pub schemtype: u8,
    pub symschem: Option<ObjId>,
    pub valid: bool,
    pub traversed: bool,
    pub infolabels: bool,
    /// Set when the object was destroyed (kept so ids stay valid).
    pub destroyed: bool,
}

impl Object {
    /// `initmem`
    pub fn new(name: &str) -> Object {
        Object {
            name: name.to_string(),
            changes: 0,
            hidden: false,
            viewscale: 0.5,
            pcorner: Point::new(-32, -32),
            bbox: BBox {
                lowerleft: Point::new(0, 0),
                width: 0,
                height: 0,
            },
            parts: Vec::new(),
            params: Vec::new(),
            schemtype: PRIMARY,
            symschem: None,
            valid: false,
            traversed: false,
            infolabels: false,
            destroyed: false,
        }
    }

    /// `match_param`: the object parameter with this key.
    pub fn param(&self, key: &str) -> Option<&OParam> {
        self.params.iter().find(|p| p.key == key)
    }

    pub fn param_mut(&mut self, key: &str) -> Option<&mut OParam> {
        self.params.iter_mut().find(|p| p.key == key)
    }

    /// The technology prefix ("analog" for "analog::nmos"; "" for "::inv"), if any.
    pub fn technology(&self) -> Option<&str> {
        self.name.find("::").map(|i| &self.name[..i])
    }
}

/// A library page (`Library`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    pub name: String,
    pub objects: Vec<ObjId>,
    /// Instances shown on the library page: (instance, virtual).
    pub instlist: Vec<(Instance, bool)>,
    /// The library page object (`libtop`), created on first use.
    pub page: Option<ObjId>,
}

/// A technology (library namespace) (`Technology`).
#[derive(Clone, Debug, PartialEq)]
pub struct Technology {
    pub flags: u8,
    pub technology: String,
    pub filename: Option<String>,
}

/// Background PostScript file of a page (`psbkground`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Background {
    pub name: Option<String>,
    pub bbox: BBox,
}

/// Per-page data (`Pagedata`).
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// The page's top instance (its object holds the drawing). `None` = empty page slot.
    pub pageinst: Option<Instance>,
    pub filename: Option<String>,
    pub background: Background,
    pub wirewidth: f32,
    pub outscale: f32,
    pub gridspace: f32,
    pub snapspace: f32,
    pub orient: i16,
    pub pmode: i16,
    pub coordstyle: i16,
    pub drawingscale: Point,
    pub pagesize: Point,
    pub margins: Point,
}

impl Page {
    /// Default page settings (`pagereset` / `initpage` with the Tcl defaults).
    pub fn new() -> Page {
        Page {
            pageinst: None,
            filename: None,
            background: Background::default(),
            wirewidth: 2.0,
            outscale: 1.0,
            gridspace: 32.0,
            snapspace: 16.0,
            orient: 0,
            pmode: 2,
            coordstyle: INTERNAL_INCHES,
            drawingscale: Point::new(1, 1),
            pagesize: Point::new(612, 792),
            margins: Point::new(72, 72),
        }
    }

    pub fn object(&self) -> Option<ObjId> {
        self.pageinst.as_ref().map(|i| i.thisobject)
    }
}

impl Default for Page {
    fn default() -> Self {
        Page::new()
    }
}

/// Font table entry (`fontinfo`).
#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    pub psname: String,
    pub family: String,
    pub scale: f32,
    pub flags: u16,
    /// Glyph objects for the 256 character codes (in the font library).
    pub encoding: Vec<Option<ObjId>>,
}

/// Color table entry (`colorindex`): pixel value and 16-bit components.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorEntry {
    pub pixel: i32,
    pub red: u16,
    pub green: u16,
    pub blue: u16,
}

impl ColorEntry {
    /// Batch-mode color from a packed pixel (r | g << 8 | b << 16), components scaled
    /// by 257 (xcircuit.c `addtocolorlist`, as fixed for batch mode).
    pub fn from_pixel(pixel: i32) -> ColorEntry {
        ColorEntry {
            pixel,
            red: 257 * (pixel & 0xff) as u16,
            green: 257 * ((pixel >> 8) & 0xff) as u16,
            blue: 257 * ((pixel >> 16) & 0xff) as u16,
        }
    }
}

/// An image used by graphic elements (`Imagedata`).
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub filename: String,
    pub width: u32,
    pub height: u32,
    /// RGB bytes, row-major.
    pub rgb: Shared<Vec<u8>>,
    pub refcount: i32,
}

/// An object alias (`alias`): duplicate definitions that were merged into `baseobj`.
#[derive(Clone, Debug, PartialEq)]
pub struct Alias {
    pub baseobj: ObjId,
    pub aliases: Vec<String>,
}

/// The whole program state that files read and write (`Globaldata` plus the font and
/// color tables).
#[derive(Clone, Debug)]
pub struct Doc {
    pub objects: Vec<Shared<Object>>,
    pub pages: Vec<Page>,
    /// User libraries; the last one is the "user library" (`USERLIB`).
    pub libs: Vec<Shared<Library>>,
    /// The font library (glyph objects).
    pub fontlib: Shared<Library>,
    /// The font character page object.
    pub fontlib_page: Option<ObjId>,
    pub fonts: Shared<Vec<Font>>,
    pub colors: Vec<ColorEntry>,
    pub technologies: Vec<Technology>,
    pub aliases: Vec<Alias>,
    pub images: Vec<Image>,
    /// Current page index (`areawin->page`).
    pub page: usize,
    /// Bus delimiter character (`areawin->buschar`).
    pub buschar: u8,
    /// File format version being read (`version`).
    pub version: String,
    /// Messages XCircuit would print (`Wprintf` / `Fprintf(stderr)`), in order.
    pub log: Vec<String>,
}

impl Default for Doc {
    fn default() -> Self {
        Doc::new()
    }
}

impl Doc {
    /// A document with XCircuit's initial layout: 10 empty pages, one user library,
    /// the 18 built-in colors (`NUMBER_OF_COLORS`).
    pub fn new() -> Doc {
        let mut d = Doc {
            objects: Vec::new(),
            pages: Vec::new(),
            libs: vec![Shared::new(Library {
                name: "User Library".into(),
                ..Library::default()
            })],
            fontlib: Shared::default(),
            fontlib_page: None,
            fonts: Shared::default(),
            colors: Vec::new(),
            technologies: Vec::new(),
            aliases: Vec::new(),
            images: Vec::new(),
            page: 0,
            buschar: b'(',
            version: PROG_VERSION.to_string(),
            log: Vec::new(),
        };
        for _ in 0..NUMBER_OF_COLORS {
            d.colors.push(ColorEntry::from_pixel(0));
        }
        for i in 0..PAGES {
            d.pages.push(Page::new());
            if i == 0 {
                d.init_page(0);
            }
        }
        d
    }

    /// A copy without the messages, to go back to. It has everything in common with this
    /// document until either is changed ([`Shared`]).
    pub fn state(&mut self) -> Doc {
        let log = std::mem::take(&mut self.log);
        let d = self.clone();
        self.log = log;
        d
    }

    /// Have in common with `old` again what is equal to it: a command may write a value
    /// that was there before, or touch an object and put it back.
    pub fn reuse(&mut self, old: &Doc) {
        for (a, b) in self.objects.iter_mut().zip(&old.objects) {
            a.reuse(b);
        }
        for (a, b) in self.libs.iter_mut().zip(&old.libs) {
            a.reuse(b);
        }
        for (a, b) in self.images.iter_mut().zip(&old.images) {
            a.rgb.reuse(&b.rgb);
        }
        self.fontlib.reuse(&old.fontlib);
        self.fonts.reuse(&old.fonts);
    }

    pub fn msg(&mut self, s: impl Into<String>) {
        self.log.push(s.into());
    }

    pub fn obj(&self, id: ObjId) -> Option<&Object> {
        self.objects.get(id.0).map(|o| &**o)
    }

    pub fn obj_mut(&mut self, id: ObjId) -> Option<&mut Object> {
        self.objects.get_mut(id.0).map(|o| &mut **o)
    }

    pub fn add_object(&mut self, o: Object) -> ObjId {
        self.objects.push(o.into());
        ObjId(self.objects.len() - 1)
    }

    /// Object name, or "" for a bad id.
    pub fn name(&self, id: ObjId) -> &str {
        self.obj(id).map(|o| o.name.as_str()).unwrap_or("")
    }

    /// Make sure page `n` exists and has a page object (`initpage`).
    pub fn init_page(&mut self, n: usize) {
        while self.pages.len() <= n {
            self.pages.push(Page::new());
        }
        if self.pages.get(n).is_some_and(|p| p.pageinst.is_none()) {
            let name = format!("Page {}", n + 1);
            let id = self.add_object(Object::new(&name));
            if let Some(p) = self.pages.get_mut(n) {
                p.pageinst = Some(Instance {
                    style: LINE_INVARIANT,
                    position: Point::new(0, 0),
                    rotation: 0.0,
                    scale: 1.0,
                    thisobject: id,
                    params: Vec::new(),
                    bbox: BBox::default(),
                    schembbox: None,
                });
            }
        }
    }

    /// The object of the current page (`topobject`).
    pub fn top(&self) -> Option<ObjId> {
        self.pages.get(self.page).and_then(|p| p.object())
    }

    /// Index of the user library (`USERLIB - LIBRARY`).
    pub fn userlib(&self) -> usize {
        self.libs.len().saturating_sub(1)
    }

    /// `is_page`: the page index showing this object, if any.
    pub fn is_page(&self, id: ObjId) -> Option<usize> {
        self.pages.iter().position(|p| p.object() == Some(id))
    }

    /// The library (index into `libs`) that holds this object, if any.
    pub fn lib_of(&self, id: ObjId) -> Option<usize> {
        self.libs.iter().position(|l| l.objects.contains(&id))
    }

    /// Find a font by PostScript name.
    pub fn font_index(&self, psname: &str) -> Option<usize> {
        self.fonts.iter().position(|f| f.psname == psname)
    }

    /// `rgb_querycolor`: an existing user color within 512 of each component.
    pub fn query_color(&self, red: i32, green: i32, blue: i32) -> Option<usize> {
        self.colors
            .iter()
            .enumerate()
            .skip(NUMBER_OF_COLORS)
            .find_map(|(i, c)| {
                ((c.red as i64 - red as i64).abs() < 512
                    && (c.green as i64 - green as i64).abs() < 512
                    && (c.blue as i64 - blue as i64).abs() < 512)
                    .then_some(i)
            })
    }

    /// `addnewcolorentry`: the table index of a pixel value, adding it if new.
    pub fn add_color_pixel(&mut self, pixel: i32) -> usize {
        if let Some(i) = self
            .colors
            .iter()
            .enumerate()
            .skip(NUMBER_OF_COLORS)
            .find_map(|(i, c)| (c.pixel == pixel).then_some(i))
        {
            return i;
        }
        self.colors.push(ColorEntry::from_pixel(pixel));
        self.colors.len() - 1
    }

    /// `rgb_alloccolor` (batch mode): table index for 16-bit components.
    pub fn alloc_color(&mut self, red: i32, green: i32, blue: i32) -> i32 {
        if let Some(i) = self.query_color(red, green, blue) {
            return i as i32;
        }
        let pix = ((red >> 8) & 0xff) | (((green >> 8) & 0xff) << 8) | (((blue >> 8) & 0xff) << 16);
        self.add_color_pixel(pix) as i32
    }

    /// `xc_alloccolor` (batch mode): pixel value for a color name or `#rrggbb`.
    pub fn named_color_pixel(name: &str) -> i32 {
        let hex = |s: &str| i32::from_str_radix(s, 16).unwrap_or(0);
        if name.len() == 7 && name.starts_with('#') && name.is_char_boundary(1) {
            let (r, g, b) = (
                hex(name.get(1..3).unwrap_or("0")),
                hex(name.get(3..5).unwrap_or("0")),
                hex(name.get(5..7).unwrap_or("0")),
            );
            return r + g * 256 + b * 65536;
        }
        if name.len() == 13 && name.starts_with('#') {
            let (r, g, b) = (
                hex(name.get(1..5).unwrap_or("0")),
                hex(name.get(5..9).unwrap_or("0")),
                hex(name.get(9..13).unwrap_or("0")),
            );
            return (r >> 8) + (g >> 8) * 256 + (b >> 8) * 65536;
        }
        if let Ok(v) = name.trim().parse::<i32>() {
            return v;
        }
        let (r, g, b) = match name.to_ascii_lowercase().as_str() {
            "black" => (0, 0, 0),
            "red" => (255, 0, 0),
            "green" => (0, 255, 0),
            "blue" => (0, 0, 255),
            "white" => (255, 255, 255),
            "gray" => (128, 128, 128),
            "yellow" => (255, 255, 0),
            "gray40" => (102, 102, 102),
            "gray60" => (153, 153, 153),
            "gray80" => (204, 204, 204),
            "gray90" => (229, 229, 229),
            "green2" => (0, 238, 0),
            "purple" => (160, 32, 240),
            "steelblue2" => (92, 172, 238),
            "red3" => (205, 0, 0),
            "tan" => (210, 180, 140),
            "brown" => (165, 42, 42),
            "pink" => (255, 192, 203),
            _ => (0, 0, 0),
        };
        r + g * 256 + b * 65536
    }

    /// Technology record by name.
    pub fn technology(&self, name: &str) -> Option<&Technology> {
        self.technologies.iter().find(|t| t.technology == name)
    }
}

/// `compare_version`: -1, 0, 1 comparing dotted version strings as C `atof` would
/// (major then minor).
pub fn compare_version(v1: &str, v2: &str) -> i32 {
    let parse = |v: &str| -> (i64, i64) {
        let mut it = v.split('.');
        let a = it.next().map(leading_int).unwrap_or(0);
        let b = it.next().map(leading_int).unwrap_or(0);
        (a, b)
    };
    let (a1, b1) = parse(v1);
    let (a2, b2) = parse(v2);
    if a1 > a2 {
        1
    } else if a1 < a2 {
        -1
    } else if b1 > b2 {
        1
    } else if b1 < b2 {
        -1
    } else {
        0
    }
}

fn leading_int(s: &str) -> i64 {
    let s = s.trim_start();
    let end = s
        .char_indices()
        .find(|(i, c)| !(c.is_ascii_digit() || (*i == 0 && (*c == '-' || *c == '+'))))
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    s.get(..end).and_then(|t| t.parse().ok()).unwrap_or(0)
}

/// `objnamecmp`: names equal ignoring leading underscores.
pub fn objname_eq(a: &str, b: &str) -> bool {
    a.trim_start_matches('_') == b.trim_start_matches('_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(compare_version("3.10", "3.7"), 1);
        assert_eq!(compare_version("2.3", "2.3"), 0);
        assert_eq!(compare_version("1.5", "2.0"), -1);
        assert_eq!(compare_version("3.9", "3.10"), -1);
    }

    #[test]
    fn colors_batch() {
        let mut d = Doc::new();
        let i = d.alloc_color(65535, 0, 0);
        assert_eq!(i as usize, NUMBER_OF_COLORS);
        let c = d.colors[i as usize];
        assert_eq!((c.red, c.green, c.blue), (65535, 0, 0));
        // within 512: same entry
        assert_eq!(d.alloc_color(65300, 100, 0), i);
        let j = d.alloc_color(0, 0, 65535);
        assert_ne!(i, j);
        assert_eq!(Doc::named_color_pixel("#ff0080"), 255 + 128 * 65536);
        assert_eq!(
            Doc::named_color_pixel("Gray40"),
            102 + 102 * 256 + 102 * 65536
        );
    }

    #[test]
    fn new_doc() {
        let d = Doc::new();
        assert_eq!(d.pages.len(), PAGES);
        assert!(d.top().is_some());
        assert_eq!(d.name(d.top().unwrap()), "Page 1");
    }

    #[test]
    fn names() {
        assert!(objname_eq("__nand", "nand"));
        let o = Object::new("analog::nmos");
        assert_eq!(o.technology(), Some("analog"));
    }
}

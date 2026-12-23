// SPDX-License-Identifier: MIT
//! XCircuit constants. Ported from xcircuit src/xcircuit.h and src/colordefs.h.

pub const PROG_VERSION: &str = "3.10";
pub const PROG_REVISION: &str = "46";

// Element types (`type` field)
pub const OBJINST: u16 = 0x01;
pub const LABEL: u16 = 0x02;
pub const POLYGON: u16 = 0x04;
pub const ARC: u16 = 0x08;
pub const SPLINE: u16 = 0x10;
pub const PATH: u16 = 0x20;
pub const GRAPHIC: u16 = 0x40;
pub const REMOVE_TAG: u16 = 0x100;
pub const NETLIST_INVALID: u16 = 0x200;
pub const SELECT_HIDE: u16 = 0x400;
pub const DRAW_HIDE: u16 = 0x800;

// Instance styles
pub const LINE_INVARIANT: u16 = 1;
pub const INST_NONETLIST: u16 = 2;

// Element styles
pub const NORMAL: u16 = 0;
pub const UNCLOSED: u16 = 1;
pub const DASHED: u16 = 2;
pub const DOTTED: u16 = 4;
pub const NOBORDER: u16 = 8;
pub const FILLED: u16 = 16;
pub const STIP0: u16 = 32;
pub const STIP1: u16 = 64;
pub const STIP2: u16 = 128;
pub const FILLSOLID: u16 = 224;
pub const OPAQUE: u16 = 256;
pub const BBOX: u16 = 512;
pub const SQUARECAP: u16 = 1024;
pub const CLIPMASK: u16 = 2048;
pub const FIXEDBBOX: u16 = 4096;

// Label anchoring
pub const NOTLEFT: u16 = 1;
pub const RIGHT: u16 = 2;
pub const NOTBOTTOM: u16 = 4;
pub const TOP: u16 = 8;
pub const FLIPINV: u16 = 16;
pub const PINVISIBLE: u16 = 32;
pub const PINNOOFFSET: u16 = 64;
pub const LATEXLABEL: u16 = 128;
pub const JUSTIFYRIGHT: u16 = 256;
pub const JUSTIFYBOTH: u16 = 512;
pub const TEXTCENTERED: u16 = 1024;
pub const RLANCHORFIELD: u16 = 3;
pub const TBANCHORFIELD: u16 = 12;
pub const NONANCHORFIELD: u16 = 2032;
pub const NONJUSTIFFIELD: u16 = 255;

// String part types
pub const TEXT_STRING: u8 = 0;
pub const SUBSCRIPT: u8 = 1;
pub const SUPERSCRIPT: u8 = 2;
pub const NORMALSCRIPT: u8 = 3;
pub const UNDERLINE: u8 = 4;
pub const OVERLINE: u8 = 5;
pub const NOLINE: u8 = 6;
pub const TABSTOP: u8 = 7;
pub const TABFORWARD: u8 = 8;
pub const TABBACKWARD: u8 = 9;
pub const HALFSPACE: u8 = 10;
pub const QTRSPACE: u8 = 11;
pub const RETURN: u8 = 12;
pub const FONT_NAME: u8 = 13;
pub const FONT_SCALE: u8 = 14;
pub const FONT_COLOR: u8 = 15;
pub const MARGINSTOP: u8 = 16;
pub const KERN: u8 = 17;
pub const PARAM_START: u8 = 18;
pub const PARAM_END: u8 = 19;

// Parameter types
pub const XC_INT: u8 = 0;
pub const XC_FLOAT: u8 = 1;
pub const XC_STRING: u8 = 2;
pub const XC_EXPR: u8 = 3;

// What a parameter represents (`enum paramwhich`)
pub const P_NUMERIC: u8 = 0;
pub const P_SUBSTRING: u8 = 1;
pub const P_POSITION_X: u8 = 2;
pub const P_POSITION_Y: u8 = 3;
pub const P_STYLE: u8 = 4;
pub const P_ANCHOR: u8 = 5;
pub const P_ANGLE1: u8 = 6;
pub const P_ANGLE2: u8 = 7;
pub const P_RADIUS: u8 = 8;
pub const P_MINOR_AXIS: u8 = 9;
pub const P_ROTATION: u8 = 10;
pub const P_SCALE: u8 = 11;
pub const P_LINEWIDTH: u8 = 12;
pub const P_COLOR: u8 = 13;
pub const P_EXPRESSION: u8 = 14;
pub const P_POSITION: u8 = 15;

pub const P_INDIRECT: u8 = 0x01;

// Schematic types
pub const PRIMARY: u8 = 0;
pub const SECONDARY: u8 = 1;
pub const TRIVIAL: u8 = 2;
pub const SYMBOL: u8 = 3;
pub const FUNDAMENTAL: u8 = 4;
pub const NONETWORK: u8 = 5;
pub const GLYPH: u8 = 6;

// Pin label types
pub const LOCAL: u8 = 1;
pub const GLOBAL: u8 = 2;
pub const INFO: u8 = 3;

// Colors (colordefs.h)
pub const NUMBER_OF_COLORS: usize = 18;
pub const BACKGROUND: i32 = 0;
pub const FOREGROUND: i32 = 1;
pub const SELECTCOLOR: i32 = 2;
pub const BBOXCOLOR: i32 = 11;
pub const LOCALPINCOLOR: i32 = 12;
pub const GLOBALPINCOLOR: i32 = 13;
pub const INFOLABELCOLOR: i32 = 14;
pub const RATSNESTCOLOR: i32 = 15;
pub const CLIPMASKCOLOR: i32 = 16;
pub const FIXEDBBOXCOLOR: i32 = 17;
pub const DEFAULTCOLOR: i32 = -1;
pub const ERRORCOLOR: i32 = -2;

// Coordinate styles
pub const DEC_INCH: i16 = 0;
pub const FRAC_INCH: i16 = 1;
pub const CM: i16 = 2;
pub const INTERNAL_INCHES: i16 = 3;

// Page / library layout
pub const PAGES: usize = 10;
pub const OUTPUTWIDTH: i32 = 80;
pub const INCHSCALE: f32 = 0.375;
pub const CMSCALE: f32 = 0.354_330_7;
pub const SUBSCALE: f32 = 0.67;
pub const TEXTHEIGHT: i32 = 28;
pub const BASELINE: i32 = 40;
pub const PADSPACE: i32 = 10;
pub const HIERARCHY_LIMIT: usize = 256;

// Technology flags
pub const TECH_CHANGED: u8 = 0x01;
pub const TECH_READONLY: u8 = 0x02;
pub const TECH_IMPORTED: u8 = 0x04;
pub const TECH_REPLACE: u8 = 0x08;
pub const TECH_REPLACE_TEMP: u8 = 0x10;
pub const TECH_USED: u8 = 0x20;
pub const TECH_PREFER: u8 = 0x40;

// SPDX-License-Identifier: MIT
//! rxc-render (L3): scene, raster and SVG/PS output.
//!
//! - [`svg`]: SVG export of a page (`xcircuit::svg`), byte-compatible with the C program.
//! - [`pdf`]: PDF export of pages (an addition; drawn like [`raster`], written with
//!   `pdf-writer`).
//! - [`raster`]: a page drawn into an RGBA8 [`Image`] ([`render_page_rgba`]), with XCircuit's
//!   line widths, caps, joins, dashes, fills and its vector fonts.
//! - [`canvas`], [`stroke`]: the anti-aliased rasterizer and the stroker underneath.
//! - [`png`], [`zlib`]: PNG encoding and decoding (no external crates).
//! - [`compare`]: image similarity for visual regression tests.

pub mod canvas;
pub mod compare;
pub mod cursor;
mod display;
pub mod pdf;
pub mod png;
pub mod raster;
pub mod stroke;
pub mod svg;
pub mod zlib;

pub use cursor::text_cursor_line;
pub use pdf::{pdf_export, pdf_export_all};
pub use png::{decode_png, decode_png_reduced, encode_png, Image, MAX_DIM};
pub use raster::{
    render_editor_view, render_instance_as_placed, render_instance_view, render_page_rgba,
    view_matrix, PinMarks, RenderOptions,
};
pub use svg::svg_export;

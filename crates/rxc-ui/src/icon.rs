// SPDX-License-Identifier: MIT
//! The application icon shown on every window (the same `.ico` the Windows programs carry).

use eframe::egui::IconData;
use std::sync::{Arc, OnceLock};

const ICO: &[u8] = include_bytes!("../../../packaging/windows/rxcircuit.ico");

/// The largest image of the `.ico` (its entries are PNG files).
fn decode() -> Option<IconData> {
    let count = u16::from_le_bytes(ICO.get(4..6)?.try_into().ok()?);
    let largest = (0..usize::from(count))
        .filter_map(|i| {
            let entry = ICO.get(6 + 16 * i..22 + 16 * i)?;
            let size = u32::from_le_bytes(entry.get(8..12)?.try_into().ok()?) as usize;
            let at = u32::from_le_bytes(entry.get(12..16)?.try_into().ok()?) as usize;
            ICO.get(at..at.checked_add(size)?)
        })
        .max_by_key(|png| png.len())?;
    let image = rxc_render::decode_png(largest).ok()?;
    Some(IconData {
        rgba: image.data,
        width: image.width,
        height: image.height,
    })
}

pub(crate) fn app_icon() -> Option<Arc<IconData>> {
    static ICON: OnceLock<Option<Arc<IconData>>> = OnceLock::new();
    ICON.get_or_init(|| decode().map(Arc::new)).clone()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_icon_decodes() {
        let icon = super::decode();
        assert!(icon.is_some_and(|i| i.width == 256
            && i.height == 256
            && i.rgba.len() == 256 * 256 * 4
            && i.rgba.chunks(4).any(|p| p.last() != Some(&0))));
    }
}

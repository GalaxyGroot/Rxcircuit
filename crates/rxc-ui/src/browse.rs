// SPDX-License-Identifier: MIT
//! The system's file chooser behind the "Browse…" button of the file dialogs.

use crate::dialogs::FileDlg;

/// Let the user pick a file, or a folder if the command takes one; it becomes the dialog's folder and chosen file, and "Okay"
/// runs the command as for a typed name.
pub(crate) fn browse(d: &mut FileDlg) {
    let mut chooser = rfd::FileDialog::new()
        .set_title(&d.title)
        .set_directory(&d.dir);
    if !d.exts.is_empty() {
        chooser = chooser
            .add_filter(d.exts.join(", "), &d.exts)
            .add_filter("All files", &["*"]);
    }
    if d.takes_folder() {
        if let Some(dir) = chooser.pick_folder() {
            d.go(dir);
        }
        return;
    }
    let picked = if d.saves() {
        chooser.set_file_name(&d.name).save_file()
    } else {
        chooser.pick_file()
    };
    let Some(path) = picked else {
        return;
    };
    if let (Some(dir), Some(name)) = (path.parent(), path.file_name()) {
        d.dir = dir.to_path_buf();
        d.name = name.to_string_lossy().into_owned();
        d.error.clear();
        d.typed = None;
    }
}

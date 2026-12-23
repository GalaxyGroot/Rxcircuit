// SPDX-License-Identifier: MIT
//! The system's file chooser behind the "Browse…" button of the file dialogs.

use crate::dialogs::FileDlg;

/// Whether the dialog's command writes the chosen file.
fn saves(cmd: &str) -> bool {
    cmd.split_whitespace().any(|w| w == "save")
}

/// Let the user pick a file; it goes into the dialog's folder and file fields, and "Okay"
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
    let picked = if saves(&d.cmd) {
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
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_saving_commands_get_a_save_chooser() {
        assert!(super::saves("xcircuit::page save %v"));
        assert!(super::saves("xcircuit::technology save %t %v"));
        assert!(!super::saves("xcircuit::page load %v -replace %t"));
        assert!(!super::saves("source %v"));
    }
}

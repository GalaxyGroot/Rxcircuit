// SPDX-License-Identifier: MIT
//! `rxcircuit-gui [file.ps]`: for double-clicking. Runs `rxcircuit gui` from the same
//! folder; on Windows neither one shows a console.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let Ok(me) = std::env::current_exe() else {
        return ExitCode::FAILURE;
    };
    let cli = me.with_file_name(format!("rxcircuit{}", std::env::consts::EXE_SUFFIX));
    let mut cmd = Command::new(cli);
    cmd.arg("gui").args(std::env::args_os().skip(1));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    match cmd.spawn() {
        Ok(_) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

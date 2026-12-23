// SPDX-License-Identifier: MIT
//! Give the Windows programs their icon.

fn main() {
    const ICON: &str = "../../packaging/windows/rxcircuit.ico";
    println!("cargo:rerun-if-changed={ICON}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon(ICON);
        if let Err(e) = resource.compile() {
            println!("cargo:warning=the programs have no icon: {e}");
        }
    }
}

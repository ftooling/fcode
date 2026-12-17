// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

fn main() {
    #[cfg(windows)]
    {
        let icon = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/brand/fcode-mark.ico"
        );
        let version = env!("CARGO_PKG_VERSION");
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon(icon)
            .set("ProductName", "fcode")
            .set("CompanyName", "Furkan Köykıran")
            .set("FileDescription", "fcode desktop coding-agent harness")
            .set("ProductVersion", version)
            .set("FileVersion", version)
            .set("LegalCopyright", "Copyright (C) 2026 Furkan Köykıran")
            .set("OriginalFilename", "fcode-desktop.exe");
        if let Err(error) = resource.compile() {
            panic!("winresource failed: {error}");
        }
    }
    tauri_build::build()
}

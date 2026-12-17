// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Regenerates every checked-in brand asset from the canonical mascot spec.
//!
//! Run with `cargo run -p fcode-brand --bin fcode-brand-gen` from the workspace
//! root. The command is deterministic: the same spec always produces the same
//! bytes, and it prints the spec hash so CI can verify provenance.

use std::fs;
use std::path::Path;
use std::process::Command;

use fcode_brand::export::{
    export_sprite_sheet_json, pack_pngs_to_ico, render_bmp_rgb24, render_fcode_mark_svg,
    render_mascot_svg,
};
use fcode_brand::mascot::{Expression, ThemeMode, spec_sha256};

/// Square canvas used for the shipped SVG masters.
const SVG_SIZE: u32 = 512;

/// Writes `contents` to `path`, creating parent directories when needed.
fn write_file(path: &str, contents: impl AsRef<[u8]>) -> Result<(), Box<dyn std::error::Error>> {
    let path = Path::new(path);
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, contents)?;
    Ok(())
}

fn convert_args(svg_path: &str, size: u32, bg: Option<&str>, target: &str) -> Vec<String> {
    let mut args = vec![
        "-background".to_string(),
        bg.unwrap_or("none").to_string(),
        svg_path.to_string(),
    ];
    if size <= 24 {
        args.push("-filter".to_string());
        args.push("Box".to_string());
    }
    args.push("-resize".to_string());
    args.push(format!("{size}x{size}"));
    args.push("-alpha".to_string());
    args.push("on".to_string());
    if bg.is_none() && size <= 24 {
        let last = size.saturating_sub(1);
        args.push("-channel".to_string());
        args.push("RGBA".to_string());
        args.push("-fill".to_string());
        args.push("rgba(0,0,0,0)".to_string());
        args.push("-draw".to_string());
        args.push(format!(
            "color 0,0 point color {last},0 point color 0,{last} point color {last},{last} point"
        ));
    }
    args.push("-define".to_string());
    args.push("png:color-type=6".to_string());
    args.push(target.to_string());
    args
}

fn try_rasterize_png(svg_path: &str, png_path: &str, size: u32, bg: Option<&str>) {
    if let Some(parent) = Path::new(png_path).parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = fs::create_dir_all(parent);
    }
    let args = convert_args(svg_path, size, bg, png_path);
    let _ = Command::new("convert").args(args).status();
}

/// Rasterizes an SVG to an in-memory 32-bit RGBA PNG at `size` square pixels.
fn rasterize_png_bytes(svg_path: &str, size: u32) -> Option<Vec<u8>> {
    let args = convert_args(svg_path, size, None, "png:-");
    let output = Command::new("convert").args(args).output().ok()?;
    if !output.status.success() || !output.stdout.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    Some(output.stdout)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let canonical = render_mascot_svg(Expression::Idle, 0, None, ThemeMode::Dark, SVG_SIZE);
    let on_dark = render_mascot_svg(
        Expression::Idle,
        0,
        Some("#0b0f14"),
        ThemeMode::Dark,
        SVG_SIZE,
    );
    let on_light = render_mascot_svg(
        Expression::Idle,
        0,
        Some("#f3f3f1"),
        ThemeMode::Light,
        SVG_SIZE,
    );

    let mark_dark = render_fcode_mark_svg(None, ThemeMode::Dark, SVG_SIZE);
    let mark_light = render_fcode_mark_svg(None, ThemeMode::Light, SVG_SIZE);
    let mark_on_dark = render_fcode_mark_svg(Some("#0b0f14"), ThemeMode::Dark, SVG_SIZE);
    let mark_on_light = render_fcode_mark_svg(Some("#f3f3f1"), ThemeMode::Light, SVG_SIZE);

    let brand_svgs = [
        (
            "assets/brand/fcode-mascot-canonical.svg",
            canonical.as_str(),
        ),
        ("assets/brand/fcode-mascot.svg", canonical.as_str()),
        ("assets/brand/fcode-mascot-on-dark.svg", on_dark.as_str()),
        ("assets/brand/fcode-mascot-on-light.svg", on_light.as_str()),
        ("assets/brand/fcode-mark.svg", mark_dark.as_str()),
        ("assets/brand/fcode-mark-light.svg", mark_light.as_str()),
        ("assets/brand/fcode-mark-on-dark.svg", mark_on_dark.as_str()),
        (
            "assets/brand/fcode-mark-on-light.svg",
            mark_on_light.as_str(),
        ),
    ];

    for &(path, contents) in &brand_svgs {
        write_file(path, contents)?;
    }

    // Remove legacy/duplicate brand artifacts so only active product assets remain.
    for obsolete in [
        "assets/brand/fcode-lockup.svg",
        "assets/brand/fcode-lockup-on-light.svg",
        "assets/brand/f-generic-mark.svg",
        "assets/brand/f-generic-mark-on-light.svg",
        "assets/brand/fcode-tool-emblem.svg",
        "assets/brand/fcode-tool-emblem-on-light.svg",
        "assets/brand/fcode-mark-master.svg",
        "assets/brand/fcode-mascot-master.svg",
        "assets/brand/fcode-mark-transparent.svg",
        "assets/brand/fcode-mark-transparent.png",
        "assets/brand/fcode-mascot-transparent.svg",
        "assets/brand/fcode-mascot-transparent.png",
        "assets/brand/fcode-mark-dark.png",
        "assets/brand/fcode-mark-light.png",
        "assets/brand/fcode-mark-on-light.png",
        "assets/brand/fcode-mascot-avatar.png",
        "assets/brand/fcode-avatar-circle.png",
        "assets/brand/fcode-avatar-square.png",
        "assets/brand/fcode-motion-pulse.gif",
        "assets/brand/fcode-motion-pulse.svg",
        "assets/brand/fcode-social-preview-1280x640.jpg",
        "assets/brand/fcode-social-preview-1280x640.png",
        "assets/brand/fcode-social-preview-1280x640.svg",
        "assets/brand/fcode-wordmark.svg",
        "assets/brand/fcode-wordmark.png",
        "assets/brand/fcode-wordmark-dark.png",
        "assets/brand/fcode-wordmark-light.png",
        "assets/brand/fcode-wordmark-light.svg",
        "assets/brand/fcode-wordmark-master.svg",
        "assets/brand/fcode-wordmark-on-dark.png",
        "assets/brand/fcode-wordmark-on-dark.svg",
        "assets/brand/fcode-wordmark-on-light.png",
        "assets/brand/fcode-wordmark-on-light.svg",
        "assets/brand/fcode-wordmark-transparent.png",
        "assets/brand/fcode-wordmark-transparent.svg",
        "apps/desktop/public/fcode-lockup.svg",
        "apps/desktop/public/fcode-lockup-on-light.svg",
        "apps/desktop/public/f-generic-mark.svg",
        "apps/desktop/public/f-generic-mark-on-light.svg",
        "apps/desktop/public/fcode-tool-emblem.svg",
        "apps/desktop/public/fcode-tool-emblem-on-light.svg",
        "apps/desktop/public/fcode-mark-master.svg",
        "apps/desktop/public/fcode-mark-on-dark.svg",
        "apps/desktop/public/fcode-mark-on-light.svg",
        "apps/desktop/public/fcode-mark-transparent.svg",
        "apps/desktop/public/fcode-mascot-canonical.svg",
        "apps/desktop/public/fcode-mascot-on-dark.svg",
        "apps/desktop/public/fcode-mascot-on-light.png",
        "apps/desktop/public/fcode-mascot-transparent.svg",
        "apps/desktop/public/fcode-mascot.png",
        "apps/desktop/public/fcode-wordmark.svg",
        "website/public/fcode-lockup.svg",
        "website/public/fcode-lockup-on-light.svg",
        "website/public/f-generic-mark.svg",
        "website/public/f-generic-mark-on-light.svg",
        "website/public/fcode-tool-emblem.svg",
        "website/public/fcode-tool-emblem-on-light.svg",
        "website/public/fcode-mark-master.svg",
        "website/public/fcode-mark-light.svg",
        "website/public/fcode-mark-on-light.svg",
        "website/public/fcode-mark-transparent.svg",
        "website/public/fcode-mascot-canonical.svg",
        "website/public/fcode-mascot-on-dark.svg",
        "website/public/fcode-mascot-on-light.svg",
        "website/public/fcode-mascot-transparent.svg",
    ] {
        let _ = fs::remove_file(obsolete);
    }

    write_file(
        "apps/desktop/src/brand/mascot-sprites.json",
        export_sprite_sheet_json(),
    )?;

    write_file(
        "assets/installer/header.bmp",
        render_bmp_rgb24(150, 57, (11, 15, 20), ThemeMode::Dark, 3, 0),
    )?;
    write_file(
        "assets/installer/sidebar.bmp",
        render_bmp_rgb24(164, 314, (11, 15, 20), ThemeMode::Dark, 7, -40),
    )?;

    for (name, contents) in [
        ("fcode-mark.svg", mark_dark.as_str()),
        ("fcode-mark-light.svg", mark_light.as_str()),
        ("fcode-mascot.svg", canonical.as_str()),
        ("fcode-mascot-on-light.svg", on_light.as_str()),
    ] {
        write_file(&format!("apps/desktop/public/{name}"), contents)?;
    }

    for (name, contents) in [
        ("fcode-mark.svg", mark_dark.as_str()),
        ("fcode-mark-on-dark.svg", mark_on_dark.as_str()),
        ("fcode-mascot.svg", canonical.as_str()),
    ] {
        write_file(&format!("website/public/{name}"), contents)?;
    }

    // Deterministically regenerate raster PNGs and ICOs when ImageMagick `convert` is available.
    if Command::new("convert").arg("-version").output().is_ok() {
        try_rasterize_png(
            "assets/brand/fcode-mark-on-dark.svg",
            "assets/brand/fcode-mark.png",
            512,
            None,
        );
        try_rasterize_png(
            "assets/brand/fcode-mark-on-dark.svg",
            "assets/brand/fcode-mark-on-dark.png",
            512,
            None,
        );
        try_rasterize_png(
            "assets/brand/fcode-mark-on-dark.svg",
            "assets/brand/apple-touch-icon.png",
            180,
            None,
        );
        try_rasterize_png(
            "assets/brand/fcode-mark-on-dark.svg",
            "assets/brand/favicon-32x32.png",
            32,
            None,
        );
        try_rasterize_png(
            "assets/brand/fcode-mark-on-dark.svg",
            "assets/brand/favicon-16x16.png",
            16,
            None,
        );
        try_rasterize_png(
            "assets/brand/fcode-mark-on-dark.svg",
            "apps/desktop/public/favicon.png",
            32,
            None,
        );
        try_rasterize_png(
            "assets/brand/fcode-mascot.svg",
            "assets/brand/fcode-mascot.png",
            512,
            None,
        );
        try_rasterize_png(
            "assets/brand/fcode-mascot-on-dark.svg",
            "assets/brand/fcode-mascot-on-dark.png",
            512,
            None,
        );
        try_rasterize_png(
            "assets/brand/fcode-mascot-on-light.svg",
            "assets/brand/fcode-mascot-on-light.png",
            512,
            None,
        );

        // Tauri desktop app icons from the fcode mark on dark badge.
        try_rasterize_png(
            "assets/brand/fcode-mark-on-dark.svg",
            "apps/desktop/src-tauri/icons/32x32.png",
            32,
            None,
        );
        try_rasterize_png(
            "assets/brand/fcode-mark-on-dark.svg",
            "apps/desktop/src-tauri/icons/64x64.png",
            64,
            None,
        );
        try_rasterize_png(
            "assets/brand/fcode-mark-on-dark.svg",
            "apps/desktop/src-tauri/icons/128x128.png",
            128,
            None,
        );
        try_rasterize_png(
            "assets/brand/fcode-mark-on-dark.svg",
            "apps/desktop/src-tauri/icons/128x128@2x.png",
            256,
            None,
        );
        try_rasterize_png(
            "assets/brand/fcode-mark-on-dark.svg",
            "apps/desktop/src-tauri/icons/icon.png",
            512,
            None,
        );

        let ico_sizes = [16u32, 24, 32, 48, 64, 128, 256];
        let ico_layers: Option<Vec<(u32, Vec<u8>)>> = ico_sizes
            .iter()
            .map(|&size| {
                rasterize_png_bytes("assets/brand/fcode-mark-on-dark.svg", size)
                    .map(|png| (size, png))
            })
            .collect();
        if let Some(layers) = ico_layers {
            let ico = pack_pngs_to_ico(&layers);
            for ico_target in [
                "assets/brand/favicon.ico",
                "assets/brand/fcode-mark.ico",
                "website/public/favicon.ico",
                "apps/desktop/src-tauri/icons/icon.ico",
            ] {
                write_file(ico_target, &ico)?;
            }
        }
    }

    println!("GENERATED_BRAND_ASSETS spec={}", spec_sha256());
    Ok(())
}

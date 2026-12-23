// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Deterministic export helpers for the fcode mascot.
//!
//! This module turns the canonical pixel spec in [`crate::mascot`] into the
//! artifacts that ship with fcode: resolution independent SVGs, a JSON sprite
//! sheet consumed by the desktop app, 24-bit Windows BMP bitmaps used by the
//! installer chrome, and 32-bit RGBA PNG-in-ICO containers for app icons.
//!
//! Every renderer is a pure function of the spec so that regenerating assets is
//! byte-for-byte reproducible.

use serde_json::{Map, Value, json};

use crate::mascot::{
    Expression, GRID_H, GRID_W, MINI_H, MINI_W, PixelToken, ThemeMode, frames, mini_frames, rgb,
    spec_sha256,
};

/// Fraction of the canvas kept as padding around the sprite on every side.
const PADDING_RATIO: f64 = 0.12;

/// Corner radius of the optional background plate, relative to the canvas.
const BACKGROUND_RADIUS_RATIO: f64 = 0.18;

/// Version stamped into the exported sprite sheet JSON.
const SPRITE_SHEET_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Formats a coordinate with at most three decimals and no trailing zeros.
fn fmt3(value: f64) -> String {
    let text = format!("{value:.3}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-0" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Resolves a pixel token to a `#rrggbb` string for the given theme.
fn token_hex(token: PixelToken, theme: ThemeMode) -> Option<String> {
    rgb(token, theme).map(|(r, g, b)| format!("#{r:02x}{g:02x}{b:02x}"))
}

/// Builds the palette array indexed by raw pixel token value.
///
/// Index `i` holds the `#rrggbb` colour of `PixelToken::from_u8(i)`, or `null`
/// when the token is fully transparent in that theme.
fn palette(theme: ThemeMode) -> Value {
    let entries = (0u8..PixelToken::ALL.len() as u8)
        .map(|raw| match token_hex(PixelToken::from_u8(raw), theme) {
            Some(hex) => Value::String(hex),
            None => Value::Null,
        })
        .collect();
    Value::Array(entries)
}

/// Renders a single mascot frame as a self-contained SVG document.
///
/// The `16x10` sprite is centred inside `viewBox="0 0 {size} {size}"` with
/// [`PADDING_RATIO`] of padding on every side, so the artwork stays crisp at
/// 20px, 72px, 108px and 512px. Each opaque pixel becomes its own `<rect>`
/// under `shape-rendering="crispEdges"`.
///
/// `frame_idx` wraps around the available frames for `expr`. When `background`
/// is `Some`, a rounded background plate is painted behind the sprite. The
/// document always carries a `<!-- spec-sha256: ... -->` provenance comment.
pub fn render_mascot_svg(
    expr: Expression,
    frame_idx: usize,
    background: Option<&str>,
    theme: ThemeMode,
    size: u32,
) -> String {
    let size_f = size as f64;
    let sha = spec_sha256();

    let mut svg = String::with_capacity(1024 + GRID_W * GRID_H * 72);
    svg.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{size}\" height=\"{size}\" \
         viewBox=\"0 0 {size} {size}\" shape-rendering=\"crispEdges\" role=\"img\" \
         aria-label=\"fcode mascot ({})\">\n",
        expr.as_str()
    ));
    svg.push_str(&format!("<!-- spec-sha256: {sha} -->\n"));

    if let Some(bg) = background {
        svg.push_str(&format!(
            "<rect width=\"{size}\" height=\"{size}\" rx=\"{}\" fill=\"{bg}\"/>\n",
            fmt3(size_f * BACKGROUND_RADIUS_RATIO)
        ));
    }

    let sheet = frames(expr);
    if !sheet.is_empty() {
        let frame = &sheet[frame_idx % sheet.len()];
        let padding = size_f * PADDING_RATIO;
        let available = (size_f - 2.0 * padding).max(0.0);
        let cell = (available / GRID_W as f64).min(available / GRID_H as f64);

        if cell > 0.0 {
            let sprite_w = cell * GRID_W as f64;
            let sprite_h = cell * GRID_H as f64;
            let origin_x = (size_f - sprite_w) / 2.0;
            let origin_y = (size_f - sprite_h) / 2.0;
            let cell_text = fmt3(cell);

            for (row, line) in frame.iter().enumerate() {
                for (col, raw) in line.iter().enumerate() {
                    let color = match token_hex(PixelToken::from_u8(*raw), theme) {
                        Some(color) => color,
                        None => continue,
                    };
                    let x = origin_x + col as f64 * cell;
                    let y = origin_y + row as f64 * cell;
                    svg.push_str(&format!(
                        "<rect x=\"{}\" y=\"{}\" width=\"{cell_text}\" height=\"{cell_text}\" \
                         fill=\"{color}\"/>\n",
                        fmt3(x),
                        fmt3(y),
                    ));
                }
            }
        }
    }

    svg.push_str("</svg>\n");
    svg
}

/// Primary foreground ink colour for vector marks.
const fn brand_fg(theme: ThemeMode) -> &'static str {
    match theme {
        ThemeMode::Dark => "#F4F5F7",
        ThemeMode::Light => "#11151B",
    }
}

/// Signature signal-red accent for the integrated terminal block in `fcode`.
const fn brand_red(theme: ThemeMode) -> &'static str {
    match theme {
        ThemeMode::Dark => "#E5484D",
        ThemeMode::Light => "#D92B22",
    }
}

/// Bold, solid geometric `f` parent brand mark shared by every `ftooling` tool.
pub fn render_parent_f_svg(theme: ThemeMode, size: u32) -> String {
    let fg = brand_fg(theme);
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 512 512\" width=\"{size}\" height=\"{size}\" role=\"img\" aria-labelledby=\"f-generic-title\">\n  <title id=\"f-generic-title\">f parent brand mark</title>\n  <g id=\"f-generic-mark\" shape-rendering=\"geometricPrecision\">\n    <path d=\"M 252 64 L 400 64 L 370 136 L 266 136 C 255 136 248 143 248 154 L 248 212 L 352 212 L 326 280 L 248 280 L 248 448 L 168 448 L 168 280 L 112 280 L 112 212 L 168 212 L 168 146 C 168 99 203 64 252 64 Z\" fill=\"{fg}\"/>\n  </g>\n</svg>\n"
    )
}

/// Compact solid product emblem paired next to the wordmark (`fcode` chevron + red terminal block).
pub fn render_fcode_emblem_svg(theme: ThemeMode, size: u32) -> String {
    let fg = brand_fg(theme);
    let red = brand_red(theme);
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 512 512\" width=\"{size}\" height=\"{size}\" role=\"img\" aria-labelledby=\"fcode-emblem-title\">\n  <title id=\"fcode-emblem-title\">fcode product emblem</title>\n  <g id=\"fcode-tool-emblem\" shape-rendering=\"geometricPrecision\">\n    <path d=\"M 104 112 L 192 112 L 312 256 L 192 400 L 104 400 L 224 256 Z\" fill=\"{fg}\"/>\n    <rect x=\"320\" y=\"328\" width=\"96\" height=\"72\" rx=\"12\" fill=\"{red}\"/>\n  </g>\n</svg>\n"
    )
}

/// Integrated `fcode` product mark built directly from the geometric `f` parent mark
/// plus a signal-red terminal cursor block integrated into its horizontal arm.
pub fn render_fcode_mark_svg(background: Option<&str>, theme: ThemeMode, size: u32) -> String {
    let fg = brand_fg(theme);
    let red = brand_red(theme);
    let rx = fmt3(512.0 * BACKGROUND_RADIUS_RATIO);
    let bg_rect = match background {
        Some(bg) => format!("  <rect width=\"512\" height=\"512\" rx=\"{rx}\" fill=\"{bg}\"/>\n"),
        None => String::new(),
    };
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 512 512\" width=\"{size}\" height=\"{size}\" role=\"img\" aria-labelledby=\"fcode-mark-title\">\n  <title id=\"fcode-mark-title\">fcode product mark</title>\n{bg_rect}  <g id=\"fcode-mark\" shape-rendering=\"geometricPrecision\">\n    <path d=\"M 230 64 L 380 64 L 350 136 L 244 136 C 233 136 226 143 226 154 L 226 212 L 306 212 L 284 280 L 226 280 L 226 448 L 146 448 L 146 280 L 92 280 L 92 212 L 146 212 L 146 146 C 146 99 181 64 230 64 Z\" fill=\"{fg}\"/>\n    <rect x=\"316\" y=\"212\" width=\"96\" height=\"68\" rx=\"12\" fill=\"{red}\"/>\n  </g>\n</svg>\n"
    )
}

/// Serialises the complete pixel spec into a pretty-printed JSON sprite sheet.
///
/// The document contains the spec hash, the grid dimensions, both theme
/// palettes, every full-size expression frame and every mini expression frame.
pub fn export_sprite_sheet_json() -> String {
    let mut expressions = Map::new();
    let mut mini = Map::new();

    for expr in Expression::ALL.iter().copied() {
        expressions.insert(expr.as_str().to_string(), json!(frames(expr)));
        mini.insert(expr.as_str().to_string(), json!(mini_frames(expr)));
    }

    let sheet = json!({
        "version": SPRITE_SHEET_VERSION,
        "specSha256": spec_sha256(),
        "width": GRID_W,
        "height": GRID_H,
        "miniWidth": MINI_W,
        "miniHeight": MINI_H,
        "palettes": {
            "dark": palette(ThemeMode::Dark),
            "light": palette(ThemeMode::Light),
        },
        "expressions": Value::Object(expressions),
        "mini": Value::Object(mini),
    });

    serde_json::to_string_pretty(&sheet).unwrap_or_else(|err| {
        // Serialising fixed-size integer arrays cannot fail in practice; keep
        // the output a valid JSON document even under memory pressure.
        format!("{{\"error\":\"{err}\"}}")
    })
}

/// Renders the idle mascot onto a 24-bit uncompressed Windows BMP.
///
/// The output is a bottom-up `BI_RGB` bitmap with a 4-byte padded row stride
/// (`((width * 3 + 3) / 4) * 4`). `bg` fills the canvas, the `Idle` frame 0
/// sprite is centred horizontally and shifted vertically by `offset_y` image
/// pixels, and each sprite pixel is drawn as a `pixel_scale` square block.
pub fn render_bmp_rgb24(
    width: u32,
    height: u32,
    bg: (u8, u8, u8),
    theme: ThemeMode,
    pixel_scale: u32,
    offset_y: i32,
) -> Vec<u8> {
    let width_usize = width as usize;
    let height_usize = height as usize;
    let stride = (width_usize * 3).div_ceil(4) * 4;
    let image_size = stride * height_usize;
    let file_size = 54 + image_size;

    let mut out = Vec::with_capacity(file_size);

    // BITMAPFILEHEADER (14 bytes).
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_size as u32).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());

    // BITMAPINFOHEADER (40 bytes).
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(image_size as u32).to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    debug_assert_eq!(out.len(), 54);

    // Top-down RGB canvas.
    let mut canvas = vec![bg; width_usize * height_usize];

    let sheet = frames(Expression::Idle);
    if let Some(frame) = sheet.first() {
        let scale = pixel_scale.max(1) as i64;
        let sprite_w = GRID_W as i64 * scale;
        let sprite_h = GRID_H as i64 * scale;
        let origin_x = (width as i64 - sprite_w) / 2;
        let origin_y = (height as i64 - sprite_h) / 2 + offset_y as i64;

        for (row, line) in frame.iter().enumerate() {
            for (col, raw) in line.iter().enumerate() {
                let color = match rgb(PixelToken::from_u8(*raw), theme) {
                    Some(color) => color,
                    None => continue,
                };
                let px0 = origin_x + col as i64 * scale;
                let py0 = origin_y + row as i64 * scale;

                for dy in 0..scale {
                    let y = py0 + dy;
                    if y < 0 || y >= height as i64 {
                        continue;
                    }
                    for dx in 0..scale {
                        let x = px0 + dx;
                        if x < 0 || x >= width as i64 {
                            continue;
                        }
                        canvas[y as usize * width_usize + x as usize] = color;
                    }
                }
            }
        }
    }

    // Bottom-up rows, BGR order, zero padded to the stride.
    for y in (0..height_usize).rev() {
        let row_start = out.len();
        for x in 0..width_usize {
            let (r, g, b) = canvas[y * width_usize + x];
            out.push(b);
            out.push(g);
            out.push(r);
        }
        while out.len() - row_start < stride {
            out.push(0);
        }
    }

    debug_assert_eq!(out.len(), file_size);
    out
}

/// Packs 32-bit RGBA PNG layers into a deterministic Windows `.ico` container.
///
/// Each `(size, png_bytes)` layer is stored verbatim as a PNG-compressed
/// `ICONDIRENTRY`. Sizes are square and must be in `1..=256`; `256` is encoded
/// as `0` in the directory entry per the ICO specification. Every entry
/// declares one colour plane and 32 bits per pixel.
///
/// # Panics
///
/// Panics when there are more than `u16::MAX` layers, when a layer size is not
/// in `1..=256`, or when the total container size exceeds `u32::MAX` bytes.
pub fn pack_pngs_to_ico(layers: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let count = u16::try_from(layers.len()).expect("ICO layer count must fit in u16");
    let header_len = 6usize + 16usize * layers.len();
    let total_len = layers
        .iter()
        .try_fold(header_len, |acc, (_, png)| acc.checked_add(png.len()))
        .expect("ICO container size overflow");
    assert!(
        u32::try_from(total_len).is_ok(),
        "ICO container exceeds u32::MAX bytes"
    );

    let mut out = Vec::with_capacity(total_len);

    // ICONDIR: reserved, type (1 = icon), image count.
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());

    let mut offset = u32::try_from(header_len).expect("ICO header fits in u32");
    for (size, png) in layers {
        assert!(
            (1..=256).contains(size),
            "ICO layer size {size} must be in 1..=256"
        );
        let encoded_dim = u8::try_from(*size).unwrap_or(0);
        let bytes_in_res = u32::try_from(png.len()).expect("ICO layer size fits in u32");

        // ICONDIRENTRY: width, height, palette, reserved, planes, bpp, length, offset.
        out.push(encoded_dim);
        out.push(encoded_dim);
        out.push(0);
        out.push(0);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&bytes_in_res.to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());

        offset = offset
            .checked_add(bytes_in_res)
            .expect("ICO layer offset overflow");
    }

    debug_assert_eq!(out.len(), header_len);
    for (_, png) in layers {
        out.extend_from_slice(png);
    }
    debug_assert_eq!(out.len(), total_len);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_is_a_crisp_self_contained_document() {
        let svg = render_mascot_svg(Expression::Idle, 0, None, ThemeMode::Dark, 72);

        assert!(svg.starts_with("<svg"));
        assert!(svg.ends_with("</svg>\n"));
        assert!(svg.contains("viewBox=\"0 0 72 72\""));
        assert!(svg.contains("shape-rendering=\"crispEdges\""));
        assert!(svg.contains("<rect"));
        assert!(svg.contains(&format!("<!-- spec-sha256: {} -->", spec_sha256())));
    }

    #[test]
    fn svg_wraps_frame_index_and_paints_background() {
        let frames_len = frames(Expression::Success).len();
        assert!(frames_len > 0);

        let svg = render_mascot_svg(
            Expression::Success,
            frames_len * 3 + 1,
            Some("#0b0f14"),
            ThemeMode::Light,
            20,
        );

        assert!(svg.contains("fill=\"#0b0f14\""));
        assert!(svg.contains("rx=\""));
        assert!(svg.contains("<rect"));
    }

    #[test]
    fn mark_svgs_use_canonical_ftooling_brand_tokens() {
        let dark = render_fcode_mark_svg(None, ThemeMode::Dark, 64);
        assert!(dark.contains("fill=\"#F4F5F7\""));
        assert!(dark.contains("fill=\"#E5484D\""));
        assert!(!dark.contains("#FF4D4D"));
    }

    #[test]
    fn sprite_sheet_json_is_valid_and_complete() {
        let raw = export_sprite_sheet_json();
        let value: Value = serde_json::from_str(&raw).expect("sprite sheet must parse");

        assert_eq!(value["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(value["specSha256"], spec_sha256());
        assert_eq!(value["width"], GRID_W);
        assert_eq!(value["height"], GRID_H);
        assert_eq!(value["miniWidth"], MINI_W);
        assert_eq!(value["miniHeight"], MINI_H);
        assert_eq!(Expression::ALL.len(), 7);

        let expressions = value["expressions"]
            .as_object()
            .expect("expressions must be an object");
        let mini = value["mini"].as_object().expect("mini must be an object");
        assert_eq!(expressions.len(), Expression::ALL.len());
        assert_eq!(mini.len(), Expression::ALL.len());

        for expr in Expression::ALL.iter().copied() {
            assert!(
                expressions.contains_key(expr.as_str()),
                "missing expression {}",
                expr.as_str()
            );
            assert!(
                mini.contains_key(expr.as_str()),
                "missing mini expression {}",
                expr.as_str()
            );
        }

        for theme in ["dark", "light"] {
            let palette = value["palettes"][theme]
                .as_array()
                .unwrap_or_else(|| panic!("missing {theme} palette"));
            assert_eq!(palette.len(), PixelToken::ALL.len());
        }
    }

    #[test]
    fn ico_packs_png_layers_with_valid_directory() {
        let sizes = [16u32, 24, 32, 48, 64, 128, 256];
        let layers: Vec<(u32, Vec<u8>)> = sizes
            .iter()
            .map(|&size| {
                let png = vec![size as u8; 32 + size as usize];
                (size, png)
            })
            .collect();
        let ico = pack_pngs_to_ico(&layers);

        assert_eq!(&ico[0..2], &0u16.to_le_bytes());
        assert_eq!(&ico[2..4], &1u16.to_le_bytes(), "type must be 1 (icon)");
        assert_eq!(
            &ico[4..6],
            &7u16.to_le_bytes(),
            "directory must hold seven layers"
        );

        let mut expected_offset = 6usize + 16 * layers.len();
        for (index, (size, png)) in layers.iter().enumerate() {
            let entry = 6 + index * 16;
            let expected_dim = if *size == 256 { 0u8 } else { *size as u8 };
            assert_eq!(ico[entry], expected_dim, "width for layer {size}");
            assert_eq!(ico[entry + 1], expected_dim, "height for layer {size}");
            assert_eq!(ico[entry + 2], 0, "palette count must be 0");
            assert_eq!(ico[entry + 3], 0, "reserved byte must be 0");
            assert_eq!(
                u16::from_le_bytes(ico[entry + 4..entry + 6].try_into().unwrap()),
                1,
                "planes must be 1"
            );
            assert_eq!(
                u16::from_le_bytes(ico[entry + 6..entry + 8].try_into().unwrap()),
                32,
                "bpp must be 32"
            );
            assert_eq!(
                u32::from_le_bytes(ico[entry + 8..entry + 12].try_into().unwrap()) as usize,
                png.len(),
                "bytes_in_res for layer {size}"
            );
            let offset =
                u32::from_le_bytes(ico[entry + 12..entry + 16].try_into().unwrap()) as usize;
            assert_eq!(offset, expected_offset, "image_offset for layer {size}");
            assert_eq!(&ico[offset..offset + png.len()], png.as_slice());
            expected_offset += png.len();
        }
        assert_eq!(expected_offset, ico.len());
    }

    #[test]
    fn bmp_has_valid_header_and_exact_length() {
        for (width, height) in [(150u32, 57u32), (164, 314)] {
            let bmp = render_bmp_rgb24(width, height, (11, 15, 20), ThemeMode::Dark, 3, 0);
            let stride = (width as usize * 3).div_ceil(4) * 4;
            let expected = 54 + stride * height as usize;

            assert_eq!(&bmp[..2], b"BM", "BMP must start with the BM signature");
            assert_eq!(bmp.len(), expected);
            assert_eq!(
                u32::from_le_bytes(bmp[2..6].try_into().unwrap()) as usize,
                expected,
                "declared file size must match the buffer length"
            );
            assert_eq!(
                u32::from_le_bytes(bmp[10..14].try_into().unwrap()),
                54,
                "pixel data must start right after both headers"
            );
            assert_eq!(
                u32::from_le_bytes(bmp[14..18].try_into().unwrap()),
                40,
                "BITMAPINFOHEADER size must be 40"
            );
            assert_eq!(
                i32::from_le_bytes(bmp[18..22].try_into().unwrap()),
                width as i32,
                "BMP width must match"
            );
            assert_eq!(
                u16::from_le_bytes(bmp[28..30].try_into().unwrap()),
                24,
                "bitmap must be 24-bit"
            );
        }
    }

    #[test]
    fn bmp_draws_visible_pixels_on_top_of_background() {
        let bg = (11u8, 15u8, 20u8);
        let bmp = render_bmp_rgb24(150, 57, bg, ThemeMode::Dark, 3, 0);
        let stride = (150usize * 3).div_ceil(4) * 4;
        let bg_bgr = [bg.2, bg.1, bg.0];

        let painted = (0..57usize)
            .flat_map(|y| {
                let row = &bmp[54 + y * stride..54 + y * stride + 150 * 3];
                row.as_chunks::<3>().0.iter().map(|px| *px != bg_bgr)
            })
            .filter(|is_painted| *is_painted)
            .count();

        assert!(painted > 0, "idle frame 0 must paint at least one pixel");
    }
}

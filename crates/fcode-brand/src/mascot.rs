// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Chunky pixel companion "Clawd" rendered as half-block terminal sprites.

use sha2::{Digest, Sha256};

/// Width of the full mascot grid in pixels.
pub const GRID_W: usize = 16;
/// Height of the full mascot grid in pixels.
pub const GRID_H: usize = 10;
/// Width of the compact mascot grid in pixels.
pub const MINI_W: usize = 10;
/// Height of the compact mascot grid in pixels.
pub const MINI_H: usize = 6;

/// One full-size animation frame.
pub type SpriteFrame = [[u8; GRID_W]; GRID_H];
/// One compact animation frame.
pub type MiniFrame = [[u8; MINI_W]; MINI_H];

// Pixel shorthands shared by every sprite below.
const T: u8 = 0; // transparent
const P: u8 = 1; // body primary
const H: u8 = 2; // body highlight
const S: u8 = 3; // body shadow
const I: u8 = 4; // eye ink
const R: u8 = 5; // accent red
const Q: u8 = 6; // signal teal
const A: u8 = 7; // signal amber
const V: u8 = 8; // signal violet

/// Palette indices used by the mascot sprites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelToken {
    /// Empty cell; renders nothing.
    Transparent = 0,
    /// Main body colour.
    BodyPrimary = 1,
    /// Top-lit body colour.
    BodyHighlight = 2,
    /// Shaded body / feet colour.
    BodyShadow = 3,
    /// Ink used for eyes and the terminal-prompt eye.
    EyeInk = 4,
    /// Signature signal-red block-cursor eye.
    AccentRed = 5,
    /// Signal ink accent.
    SignalTeal = 6,
    /// Amber signal accent.
    SignalAmber = 7,
    /// Violet signal accent.
    SignalViolet = 8,
}

impl PixelToken {
    /// Every token in index order.
    pub const ALL: [Self; 9] = [
        PixelToken::Transparent,
        PixelToken::BodyPrimary,
        PixelToken::BodyHighlight,
        PixelToken::BodyShadow,
        PixelToken::EyeInk,
        PixelToken::AccentRed,
        PixelToken::SignalTeal,
        PixelToken::SignalAmber,
        PixelToken::SignalViolet,
    ];

    /// Maps a sprite byte to a token; unknown values become [`PixelToken::Transparent`].
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => PixelToken::BodyPrimary,
            2 => PixelToken::BodyHighlight,
            3 => PixelToken::BodyShadow,
            4 => PixelToken::EyeInk,
            5 => PixelToken::AccentRed,
            6 => PixelToken::SignalTeal,
            7 => PixelToken::SignalAmber,
            8 => PixelToken::SignalViolet,
            _ => PixelToken::Transparent,
        }
    }
}

/// Terminal theme the palette is tuned for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    /// Dark background.
    Dark,
    /// Light background.
    Light,
}

/// Colour capability of the target terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    /// 24-bit RGB.
    Truecolor,
    /// 256-colour palette.
    Ansi256,
    /// 16-colour palette.
    Ansi16,
    /// No colour at all.
    Mono,
}

/// Mood of the companion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Expression {
    /// Quiet idle with a blinking prompt cursor.
    Idle,
    /// Eyes closed to dashes.
    Blink,
    /// Pulsing visor and a floating thought pixel.
    Thinking,
    /// Amber tool sparks while work happens.
    Working,
    /// Ear tips lit with signal ink and violet.
    Swarm,
    /// Happy `^ ^` eyes and a signal ink spark.
    Success,
    /// `x x` alert eyes with a crimson pulse.
    Error,
}

impl Expression {
    /// Every expression.
    pub const ALL: [Self; 7] = [
        Expression::Idle,
        Expression::Blink,
        Expression::Thinking,
        Expression::Working,
        Expression::Swarm,
        Expression::Success,
        Expression::Error,
    ];

    /// Stable machine-readable name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Expression::Idle => "idle",
            Expression::Blink => "blink",
            Expression::Thinking => "thinking",
            Expression::Working => "working",
            Expression::Swarm => "swarm",
            Expression::Success => "success",
            Expression::Error => "error",
        }
    }

    /// Maps a runtime state label to an expression, defaulting to idle.
    pub fn from_state(label: &str) -> Self {
        match label {
            "blink" => Expression::Blink,
            "thinking" | "waiting for approval" => Expression::Thinking,
            "working" | "running tool" => Expression::Working,
            "swarm" | "swarm active" => Expression::Swarm,
            "success" | "verified" | "completed" => Expression::Success,
            "error" | "failed" => Expression::Error,
            _ => Expression::Idle,
        }
    }
}

/// One character cell produced by half-block folding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HalfBlockCell {
    /// Glyph to print.
    pub ch: char,
    /// Foreground token, if any.
    pub fg: Option<PixelToken>,
    /// Background token, if any.
    pub bg: Option<PixelToken>,
}

macro_rules! cell {
    ($top:expr, $bot:expr) => {
        if $top == T && $bot == T {
            HalfBlockCell {
                ch: ' ',
                fg: None,
                bg: None,
            }
        } else if $top == $bot {
            HalfBlockCell {
                ch: '█',
                fg: Some(PixelToken::from_u8($top)),
                bg: None,
            }
        } else if $bot == T {
            HalfBlockCell {
                ch: '▀',
                fg: Some(PixelToken::from_u8($top)),
                bg: None,
            }
        } else if $top == T {
            HalfBlockCell {
                ch: '▄',
                fg: Some(PixelToken::from_u8($bot)),
                bg: None,
            }
        } else {
            HalfBlockCell {
                ch: '▀',
                fg: Some(PixelToken::from_u8($top)),
                bg: Some(PixelToken::from_u8($bot)),
            }
        }
    };
}

static IDLE: [SpriteFrame; 3] = [
    [
        [T, T, T, T, H, P, T, T, T, T, P, H, T, T, T, T],
        [T, T, T, P, H, H, H, H, H, H, H, H, P, T, T, T],
        [T, T, P, P, P, P, P, P, P, P, P, P, P, P, T, T],
        [T, T, P, P, I, I, I, P, P, R, R, R, P, P, T, T],
        [T, T, P, P, I, Q, I, P, P, R, R, R, P, P, T, T],
        [T, T, P, P, I, I, I, P, P, R, R, R, P, P, T, T],
        [T, S, P, P, P, P, P, R, R, P, P, P, P, P, S, T],
        [T, S, P, P, P, P, P, S, S, P, P, P, P, P, S, T],
        [T, T, S, P, P, P, P, P, P, P, P, P, P, S, T, T],
        [T, T, T, S, P, P, T, T, T, T, P, P, S, T, T, T],
    ],
    [
        [T, T, T, T, P, H, T, T, T, T, H, P, T, T, T, T],
        [T, T, T, P, H, H, H, H, H, H, H, H, P, T, T, T],
        [T, T, P, P, P, P, P, P, P, P, P, P, P, P, T, T],
        [T, T, P, P, I, I, I, P, P, R, R, R, P, P, T, T],
        [T, T, P, P, Q, I, I, P, P, R, R, R, P, P, T, T],
        [T, T, P, P, I, I, I, P, P, R, R, R, P, P, T, T],
        [T, S, P, P, P, P, P, R, R, P, P, P, P, P, S, T],
        [T, S, P, P, P, P, P, S, S, P, P, P, P, P, S, T],
        [T, T, S, P, P, P, P, P, P, P, P, P, P, S, T, T],
        [T, T, T, S, P, P, T, T, T, T, P, P, S, T, T, T],
    ],
    [
        [T, T, T, T, H, P, T, T, T, T, P, H, T, T, T, T],
        [T, T, T, P, H, H, H, H, H, H, H, H, P, T, T, T],
        [T, T, P, P, P, P, P, P, P, P, P, P, P, P, T, T],
        [T, T, P, P, I, I, I, P, P, R, R, R, P, P, T, T],
        [T, T, P, P, I, I, Q, P, P, R, R, R, P, P, T, T],
        [T, T, P, P, I, I, I, P, P, R, R, R, P, P, T, T],
        [T, S, P, P, P, P, P, R, R, P, P, P, P, P, S, T],
        [T, S, P, P, P, P, P, S, S, P, P, P, P, P, S, T],
        [T, T, S, P, P, P, P, P, P, P, P, P, P, S, T, T],
        [T, T, T, S, P, P, T, T, T, T, P, P, S, T, T, T],
    ],
];

const BLINK_TOP: [[u8; GRID_W]; 3] = [
    [T, T, T, T, H, P, T, T, T, T, P, H, T, T, T, T],
    [T, T, T, P, H, H, H, H, H, H, H, H, P, T, T, T],
    [T, T, P, P, P, P, P, P, P, P, P, P, P, P, T, T],
];

const BLINK_ROWS: [[u8; GRID_W]; 7] = [
    [T, T, P, P, P, P, P, P, P, P, P, P, P, P, T, T],
    [T, T, P, P, I, I, I, P, P, R, R, R, P, P, T, T],
    [T, T, P, P, P, P, P, P, P, P, P, P, P, P, T, T],
    [T, S, P, P, P, P, P, R, R, P, P, P, P, P, S, T],
    [T, S, P, P, P, P, P, S, S, P, P, P, P, P, S, T],
    [T, T, S, P, P, P, P, P, P, P, P, P, P, S, T, T],
    [T, T, T, S, P, P, T, T, T, T, P, P, S, T, T, T],
];

static BLINK: [SpriteFrame; 2] = {
    let mut a = [[0u8; GRID_W]; GRID_H];
    let mut b = [[0u8; GRID_W]; GRID_H];
    let mut r = 0;
    while r < 3 {
        let mut c = 0;
        while c < GRID_W {
            a[r][c] = BLINK_TOP[r][c];
            b[r][c] = BLINK_TOP[r][c];
            c += 1;
        }
        r += 1;
    }
    a[0][4] = H;
    a[0][5] = P;
    b[0][4] = P;
    b[0][5] = H;
    a[0][10] = P;
    a[0][11] = H;
    b[0][10] = H;
    b[0][11] = P;
    let mut r = 0;
    while r < 7 {
        let mut c = 0;
        while c < GRID_W {
            a[r + 3][c] = BLINK_ROWS[r][c];
            b[r + 3][c] = BLINK_ROWS[r][c];
            c += 1;
        }
        r += 1;
    }
    [a, b]
};

const fn thinking_frame(vis: u8, thought: u8) -> SpriteFrame {
    let mut f = IDLE[0];
    f[3][4] = vis;
    f[3][5] = vis;
    f[3][6] = vis;
    f[3][9] = vis;
    f[3][10] = vis;
    f[3][11] = vis;
    f[4][4] = vis;
    f[4][6] = vis;
    f[4][9] = vis;
    f[4][11] = vis;
    f[5][4] = vis;
    f[5][5] = vis;
    f[5][6] = vis;
    f[5][9] = vis;
    f[5][10] = vis;
    f[5][11] = vis;
    let (tr, tc) = if thought == 0 { (0, 13) } else { (1, 14) };
    f[tr][tc] = vis;
    f
}

static THINKING: [SpriteFrame; 4] = [
    thinking_frame(V, 0),
    thinking_frame(A, 0),
    thinking_frame(A, 1),
    thinking_frame(V, 1),
];

const fn working_frame(fr: usize) -> SpriteFrame {
    let mut f = IDLE[0];
    match fr {
        0 => f[2][15] = A,
        1 => f[1][14] = A,
        2 => f[0][13] = A,
        _ => {
            f[1][14] = A;
            f[4][10] = A;
        }
    }
    f
}

static WORKING: [SpriteFrame; 4] = [
    working_frame(0),
    working_frame(1),
    working_frame(2),
    working_frame(3),
];

const fn swarm_frame(tip_l: u8, tip_r: u8, orb_l: bool) -> SpriteFrame {
    let mut f = IDLE[0];
    f[0][4] = tip_l;
    f[0][5] = P;
    f[0][10] = P;
    f[0][11] = tip_r;
    if orb_l {
        f[1][1] = tip_l;
    } else {
        f[1][14] = tip_r;
    }
    f
}

static SWARM: [SpriteFrame; 4] = [
    swarm_frame(Q, V, true),
    swarm_frame(V, Q, false),
    swarm_frame(Q, V, false),
    swarm_frame(V, Q, true),
];

const fn success_frame(frame: usize) -> SpriteFrame {
    let mut f = IDLE[0];
    f[4][4] = T;
    f[4][6] = T;
    f[4][9] = T;
    f[4][11] = T;
    if frame % 2 == 1 {
        f[2][15] = Q;
    } else {
        f[1][14] = Q;
    }
    f
}

static SUCCESS: [SpriteFrame; 4] = [
    success_frame(0),
    success_frame(1),
    success_frame(2),
    success_frame(3),
];

const fn error_frame(frame: usize) -> SpriteFrame {
    let mut f = IDLE[0];
    let l = if frame == 0 { I } else { R };
    f[4][4] = T;
    f[4][6] = T;
    f[4][9] = T;
    f[4][11] = T;
    f[3][4] = l;
    f[3][6] = l;
    f[5][4] = l;
    f[5][6] = l;
    f[0][4] = R;
    f[0][11] = R;
    if frame == 1 {
        f[2][15] = R;
    } else {
        f[1][14] = R;
    }
    f
}

static ERROR: [SpriteFrame; 2] = [error_frame(0), error_frame(1)];

static MINI_IDLE: [MiniFrame; 2] = [
    [
        [T, T, T, H, T, T, H, T, T, T],
        [T, T, P, H, H, H, H, P, T, T],
        [T, P, P, I, I, P, R, R, P, T],
        [T, P, P, I, Q, P, R, R, P, T],
        [T, S, P, P, R, R, P, P, S, T],
        [T, T, S, P, T, T, P, S, T, T],
    ],
    [
        [T, T, T, H, T, T, H, T, T, T],
        [T, T, P, H, H, H, H, P, T, T],
        [T, P, P, I, I, P, R, R, P, T],
        [T, P, P, Q, I, P, R, R, P, T],
        [T, S, P, P, R, R, P, P, S, T],
        [T, T, S, P, T, T, P, S, T, T],
    ],
];

static MINI_BLINK: [MiniFrame; 2] = [
    [
        [T, T, T, H, T, T, H, T, T, T],
        [T, T, P, H, H, H, H, P, T, T],
        [T, P, P, P, P, P, P, P, P, T],
        [T, P, P, I, I, P, R, R, P, T],
        [T, S, P, P, R, R, P, P, S, T],
        [T, T, S, P, T, T, P, S, T, T],
    ],
    [
        [T, T, T, P, T, T, P, T, T, T],
        [T, T, P, H, H, H, H, P, T, T],
        [T, P, P, P, P, P, P, P, P, T],
        [T, P, P, I, I, P, R, R, P, T],
        [T, S, P, P, R, R, P, P, S, T],
        [T, T, S, P, T, T, P, S, T, T],
    ],
];

const fn mini_thinking(vis: u8, top: bool) -> MiniFrame {
    let mut f = MINI_IDLE[0];
    f[2][3] = vis;
    f[2][4] = vis;
    f[2][6] = vis;
    f[2][7] = vis;
    if top {
        f[0][8] = vis;
    } else {
        f[1][8] = vis;
    }
    f
}

static MINI_THINKING: [MiniFrame; 2] = [mini_thinking(V, true), mini_thinking(A, false)];

const fn mini_working(frame: usize) -> MiniFrame {
    let mut f = MINI_IDLE[0];
    if frame == 0 {
        f[2][9] = A;
    } else {
        f[1][9] = A;
    }
    f
}

static MINI_WORKING: [MiniFrame; 2] = [mini_working(0), mini_working(1)];

const fn mini_swarm(tip_l: u8, tip_r: u8) -> MiniFrame {
    let mut f = MINI_IDLE[0];
    f[0][3] = tip_l;
    f[0][6] = tip_r;
    f
}

static MINI_SWARM: [MiniFrame; 2] = [mini_swarm(Q, V), mini_swarm(V, Q)];

const fn mini_success(frame: usize) -> MiniFrame {
    let mut f = MINI_IDLE[0];
    f[2][3] = T;
    f[3][3] = I;
    f[3][4] = T;
    if frame == 0 {
        f[2][9] = Q;
    } else {
        f[1][9] = Q;
    }
    f
}

static MINI_SUCCESS: [MiniFrame; 2] = [mini_success(0), mini_success(1)];

const fn mini_error(frame: usize) -> MiniFrame {
    let mut f = MINI_IDLE[0];
    let c = if frame == 0 { I } else { R };
    f[0][3] = R;
    f[0][6] = R;
    f[2][3] = T;
    f[2][4] = c;
    f[2][6] = R;
    f[2][7] = T;
    f[3][3] = c;
    f[3][4] = T;
    f[3][6] = R;
    f[3][7] = T;
    f
}

static MINI_ERROR: [MiniFrame; 2] = [mini_error(0), mini_error(1)];

/// Animation frames for a full-size expression.
pub fn frames(expr: Expression) -> &'static [SpriteFrame] {
    match expr {
        Expression::Idle => &IDLE,
        Expression::Blink => &BLINK,
        Expression::Thinking => &THINKING,
        Expression::Working => &WORKING,
        Expression::Swarm => &SWARM,
        Expression::Success => &SUCCESS,
        Expression::Error => &ERROR,
    }
}

/// Animation frames for a compact expression.
pub fn mini_frames(expr: Expression) -> &'static [MiniFrame] {
    match expr {
        Expression::Idle => &MINI_IDLE,
        Expression::Blink => &MINI_BLINK,
        Expression::Thinking => &MINI_THINKING,
        Expression::Working => &MINI_WORKING,
        Expression::Swarm => &MINI_SWARM,
        Expression::Success => &MINI_SUCCESS,
        Expression::Error => &MINI_ERROR,
    }
}

/// sRGB colour for a token under a theme; `None` for transparent cells.
pub const fn rgb(token: PixelToken, theme: ThemeMode) -> Option<(u8, u8, u8)> {
    let c: (u8, u8, u8) = match (token, theme) {
        (PixelToken::Transparent, _) => return None,
        (PixelToken::BodyPrimary, ThemeMode::Dark) => (0xF4, 0xF5, 0xF7),
        (PixelToken::BodyHighlight, ThemeMode::Dark) => (0xFF, 0xFF, 0xFF),
        (PixelToken::BodyShadow, ThemeMode::Dark) => (0x7C, 0x8A, 0x99),
        (PixelToken::EyeInk, ThemeMode::Dark) => (0x09, 0x0D, 0x12),
        (PixelToken::AccentRed, ThemeMode::Dark) => (0xE5, 0x48, 0x4D),
        (PixelToken::SignalTeal, ThemeMode::Dark) => (0xFF, 0x6B, 0x70),
        (PixelToken::SignalAmber, ThemeMode::Dark) => (0xF5, 0xC4, 0x51),
        (PixelToken::SignalViolet, ThemeMode::Dark) => (0xB4, 0x8E, 0xAD),
        (PixelToken::BodyPrimary, ThemeMode::Light) => (0x1B, 0x1F, 0x27),
        (PixelToken::BodyHighlight, ThemeMode::Light) => (0x37, 0x41, 0x51),
        (PixelToken::BodyShadow, ThemeMode::Light) => (0x9C, 0xA3, 0xAF),
        (PixelToken::EyeInk, ThemeMode::Light) => (0xF3, 0xF3, 0xF1),
        (PixelToken::AccentRed, ThemeMode::Light) => (0xD9, 0x2B, 0x22),
        (PixelToken::SignalTeal, ThemeMode::Light) => (0x0E, 0x7C, 0x7B),
        (PixelToken::SignalAmber, ThemeMode::Light) => (0xB4, 0x53, 0x09),
        (PixelToken::SignalViolet, ThemeMode::Light) => (0x7E, 0x22, 0xCE),
    };
    Some(c)
}

/// `#RRGGBB` colour for a token under a theme; `None` for transparent cells.
pub const fn hex(token: PixelToken, theme: ThemeMode) -> Option<&'static str> {
    match token {
        PixelToken::Transparent => None,
        PixelToken::BodyPrimary => Some(if matches!(theme, ThemeMode::Dark) {
            "#F4F5F7"
        } else {
            "#1B1F27"
        }),
        PixelToken::BodyHighlight => Some(if matches!(theme, ThemeMode::Dark) {
            "#FFFFFF"
        } else {
            "#374151"
        }),
        PixelToken::BodyShadow => Some(if matches!(theme, ThemeMode::Dark) {
            "#7C8A99"
        } else {
            "#9CA3AF"
        }),
        PixelToken::EyeInk => Some(if matches!(theme, ThemeMode::Dark) {
            "#090D12"
        } else {
            "#F3F3F1"
        }),
        PixelToken::AccentRed => Some(if matches!(theme, ThemeMode::Dark) {
            "#E5484D"
        } else {
            "#D92B22"
        }),
        PixelToken::SignalTeal => Some(if matches!(theme, ThemeMode::Dark) {
            "#FF6B70"
        } else {
            "#0E7C7B"
        }),
        PixelToken::SignalAmber => Some(if matches!(theme, ThemeMode::Dark) {
            "#F5C451"
        } else {
            "#B45309"
        }),
        PixelToken::SignalViolet => Some(if matches!(theme, ThemeMode::Dark) {
            "#B48EAD"
        } else {
            "#7E22CE"
        }),
    }
}

/// Full mascot folded into 5 half-block rows of 16 cells.
pub fn render_halfblock_rows(expr: Expression, tick: u64) -> Vec<Vec<HalfBlockCell>> {
    let fs = frames(expr);
    let f = &fs[(tick as usize) % fs.len()];
    let mut out = Vec::with_capacity(GRID_H / 2);
    for r in 0..GRID_H / 2 {
        let mut row = Vec::with_capacity(GRID_W);
        for c in 0..GRID_W {
            row.push(cell!(f[2 * r][c], f[2 * r + 1][c]));
        }
        out.push(row);
    }
    out
}

/// Compact mascot folded into 3 half-block rows of 10 cells.
pub fn render_mini_halfblock_rows(expr: Expression, tick: u64) -> Vec<Vec<HalfBlockCell>> {
    let fs = mini_frames(expr);
    let f = &fs[(tick as usize) % fs.len()];
    let mut out = Vec::with_capacity(MINI_H / 2);
    for r in 0..MINI_H / 2 {
        let mut row = Vec::with_capacity(MINI_W);
        for c in 0..MINI_W {
            row.push(cell!(f[2 * r][c], f[2 * r + 1][c]));
        }
        out.push(row);
    }
    out
}

fn ansi256(token: PixelToken, theme: ThemeMode) -> Option<u8> {
    match (token, theme) {
        (PixelToken::Transparent, _) => None,
        (PixelToken::BodyPrimary, ThemeMode::Dark) => Some(255),
        (PixelToken::BodyHighlight, ThemeMode::Dark) => Some(231),
        (PixelToken::BodyShadow, ThemeMode::Dark) => Some(244),
        (PixelToken::EyeInk, ThemeMode::Dark) => Some(16),
        (PixelToken::AccentRed, ThemeMode::Dark) => Some(167),
        (PixelToken::SignalTeal, ThemeMode::Dark) => Some(203),
        (PixelToken::SignalAmber, ThemeMode::Dark) => Some(221),
        (PixelToken::SignalViolet, ThemeMode::Dark) => Some(146),
        (PixelToken::BodyPrimary, ThemeMode::Light) => Some(16),
        (PixelToken::BodyHighlight, ThemeMode::Light) => Some(236),
        (PixelToken::BodyShadow, ThemeMode::Light) => Some(247),
        (PixelToken::EyeInk, ThemeMode::Light) => Some(231),
        (PixelToken::AccentRed, ThemeMode::Light) => Some(160),
        (PixelToken::SignalTeal, ThemeMode::Light) => Some(30),
        (PixelToken::SignalAmber, ThemeMode::Light) => Some(130),
        (PixelToken::SignalViolet, ThemeMode::Light) => Some(97),
    }
}

fn ansi16(token: PixelToken, theme: ThemeMode) -> Option<&'static str> {
    match (token, theme) {
        (PixelToken::Transparent, _) => None,
        (PixelToken::BodyPrimary | PixelToken::BodyHighlight, ThemeMode::Dark) => Some("97"),
        (PixelToken::BodyShadow, ThemeMode::Dark) => Some("90"),
        (PixelToken::EyeInk, ThemeMode::Dark) => Some("30"),
        (PixelToken::AccentRed, ThemeMode::Dark) => Some("91"),
        (PixelToken::SignalTeal, ThemeMode::Dark) => Some("91"),
        (PixelToken::SignalAmber, ThemeMode::Dark) => Some("93"),
        (PixelToken::SignalViolet, ThemeMode::Dark) => Some("95"),
        (PixelToken::BodyPrimary | PixelToken::BodyHighlight, ThemeMode::Light) => Some("30"),
        (PixelToken::BodyShadow, ThemeMode::Light) => Some("37"),
        (PixelToken::EyeInk, ThemeMode::Light) => Some("97"),
        (PixelToken::AccentRed, ThemeMode::Light) => Some("91"),
        (PixelToken::SignalTeal, ThemeMode::Light) => Some("36"),
        (PixelToken::SignalAmber, ThemeMode::Light) => Some("33"),
        (PixelToken::SignalViolet, ThemeMode::Light) => Some("35"),
    }
}

fn paint(out: &mut String, cell: &HalfBlockCell, theme: ThemeMode, mode: ColorMode) {
    match mode {
        ColorMode::Mono => out.push(cell.ch),
        ColorMode::Truecolor => {
            if let Some((r, g, b)) = cell.fg.and_then(|t| rgb(t, theme)) {
                out.push_str(&format!("\x1b[38;2;{r};{g};{b}m"));
            }
            if let Some((r, g, b)) = cell.bg.and_then(|t| rgb(t, theme)) {
                out.push_str(&format!("\x1b[48;2;{r};{g};{b}m"));
            }
            out.push(cell.ch);
        }
        ColorMode::Ansi256 => {
            if let Some(n) = cell.fg.and_then(|t| ansi256(t, theme)) {
                out.push_str(&format!("\x1b[38;5;{n}m"));
            }
            if let Some(n) = cell.bg.and_then(|t| ansi256(t, theme)) {
                out.push_str(&format!("\x1b[48;5;{n}m"));
            }
            out.push(cell.ch);
        }
        ColorMode::Ansi16 => {
            if let Some(c) = cell.fg.and_then(|t| ansi16(t, theme)) {
                out.push_str("\x1b[");
                out.push_str(c);
                out.push('m');
            }
            if let Some(c) = cell.bg.and_then(|t| ansi16(t, theme)) {
                // SGR background codes are the foreground code shifted by 10.
                let bg = c.parse::<u32>().unwrap_or(37) + 10;
                out.push_str(&format!("\x1b[{bg}m"));
            }
            out.push(cell.ch);
        }
    }
}

/// Renders the mascot as coloured terminal lines (5 rows, or 3 when compact).
pub fn render_ansi_lines(
    expr: Expression,
    tick: u64,
    theme: ThemeMode,
    color_mode: ColorMode,
    compact: bool,
) -> Vec<String> {
    let rows = if compact {
        render_mini_halfblock_rows(expr, tick)
    } else {
        render_halfblock_rows(expr, tick)
    };
    rows.iter()
        .map(|row| {
            let mut line = String::new();
            for cell in row {
                paint(&mut line, cell, theme, color_mode);
            }
            if color_mode != ColorMode::Mono {
                line.push_str("\x1b[0m");
            }
            line
        })
        .collect()
}

fn companion_glyph(expr: Expression, tick: u64) -> &'static str {
    let even = tick.is_multiple_of(2);
    match expr {
        Expression::Idle => {
            if even {
                "▀▄"
            } else {
                "▄▀"
            }
        }
        Expression::Blink => "-‿-",
        Expression::Thinking => {
            if even {
                "▀·"
            } else {
                "▀•"
            }
        }
        Expression::Working => {
            if even {
                "▀▙"
            } else {
                "▄▟"
            }
        }
        Expression::Swarm => {
            if even {
                "~▀"
            } else {
                "▀~"
            }
        }
        Expression::Success => "^-^",
        Expression::Error => "x_x",
    }
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// One-line companion status: glyph, expression and label (JSON when asked).
pub fn render_statusline(
    expr: Expression,
    tick: u64,
    label: &str,
    _color_mode: ColorMode,
    json_out: bool,
) -> String {
    if json_out {
        format!(
            "{{\"expression\":\"{}\",\"tick\":{},\"status\":\"{}\"}}",
            expr.as_str(),
            tick,
            escape_json(label)
        )
    } else {
        format!(
            "{} {} {}",
            companion_glyph(expr, tick),
            expr.as_str(),
            label
        )
    }
}

/// Deterministic SHA-256 over every canonical frame of every expression.
pub fn spec_sha256() -> String {
    let mut hasher = Sha256::new();
    for expr in Expression::ALL {
        hasher.update(expr.as_str().as_bytes());
        for frame in frames(expr) {
            for row in frame {
                hasher.update(row);
            }
        }
        for frame in mini_frames(expr) {
            for row in frame {
                hasher.update(row);
            }
        }
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_expressions_have_frames() {
        for expr in Expression::ALL {
            assert!(frames(expr).len() >= 2, "{} frames", expr.as_str());
            assert!(
                mini_frames(expr).len() >= 2,
                "{} mini frames",
                expr.as_str()
            );
        }
        assert_eq!(Expression::ALL.len(), 7);
    }

    #[test]
    fn sprite_dimensions_and_render_shapes() {
        assert_eq!(GRID_H, IDLE[0].len());
        assert_eq!(GRID_W, IDLE[0][0].len());
        assert_eq!(MINI_H, MINI_IDLE[0].len());
        assert_eq!(MINI_W, MINI_IDLE[0][0].len());
        for expr in Expression::ALL {
            for tick in 0..6u64 {
                let rows = render_halfblock_rows(expr, tick);
                assert_eq!(rows.len(), 5);
                for row in &rows {
                    assert_eq!(row.len(), 16);
                }
                let mini = render_mini_halfblock_rows(expr, tick);
                assert_eq!(mini.len(), 3);
                for row in &mini {
                    assert_eq!(row.len(), 10);
                }
            }
        }
    }

    #[test]
    fn tokens_round_trip() {
        for tok in PixelToken::ALL {
            let v = tok as u8;
            assert_eq!(PixelToken::from_u8(v), tok);
        }
        assert_eq!(PixelToken::from_u8(42), PixelToken::Transparent);
    }

    #[test]
    fn dark_palette_matches_canonical_ftooling_tokens() {
        let expected = [
            (PixelToken::BodyPrimary, "#F4F5F7", (0xF4, 0xF5, 0xF7)),
            (PixelToken::BodyHighlight, "#FFFFFF", (0xFF, 0xFF, 0xFF)),
            (PixelToken::BodyShadow, "#7C8A99", (0x7C, 0x8A, 0x99)),
            (PixelToken::EyeInk, "#090D12", (0x09, 0x0D, 0x12)),
            (PixelToken::AccentRed, "#E5484D", (0xE5, 0x48, 0x4D)),
            (PixelToken::SignalTeal, "#FF6B70", (0xFF, 0x6B, 0x70)),
        ];
        for (token, hex_value, rgb_value) in expected {
            assert_eq!(hex(token, ThemeMode::Dark), Some(hex_value));
            assert_eq!(rgb(token, ThemeMode::Dark), Some(rgb_value));
        }
    }

    #[test]
    fn dark_and_light_palettes_differ() {
        for tok in PixelToken::ALL {
            if tok == PixelToken::Transparent {
                assert_eq!(rgb(tok, ThemeMode::Dark), None);
                assert_eq!(hex(tok, ThemeMode::Light), None);
                continue;
            }
            let d = rgb(tok, ThemeMode::Dark);
            let l = rgb(tok, ThemeMode::Light);
            assert!(d.is_some() && l.is_some());
            assert_ne!(d, l, "{tok:?}");
            let h = hex(tok, ThemeMode::Dark).unwrap();
            assert_eq!(h.len(), 7);
            assert!(h.starts_with('#'));
        }
    }

    #[test]
    fn expression_labels_and_states() {
        let names: Vec<&str> = Expression::ALL.iter().map(|e| e.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "idle", "blink", "thinking", "working", "swarm", "success", "error"
            ]
        );
        let cases: [(&str, Expression); 13] = [
            ("idle", Expression::Idle),
            ("blink", Expression::Blink),
            ("thinking", Expression::Thinking),
            ("waiting for approval", Expression::Thinking),
            ("working", Expression::Working),
            ("running tool", Expression::Working),
            ("swarm", Expression::Swarm),
            ("swarm active", Expression::Swarm),
            ("success", Expression::Success),
            ("verified", Expression::Success),
            ("completed", Expression::Success),
            ("error", Expression::Error),
            ("failed", Expression::Error),
        ];
        for (label, want) in cases {
            assert_eq!(Expression::from_state(label), want, "{label}");
        }
        assert_eq!(Expression::from_state("nonsense"), Expression::Idle);
    }

    #[test]
    fn spec_hash_is_stable_hex() {
        let h = spec_sha256();
        assert_eq!(h.len(), 64);
        assert!(h.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(h, spec_sha256());
    }

    #[test]
    fn statusline_plain_and_json() {
        let line = render_statusline(Expression::Idle, 3, "hello", ColorMode::Mono, false);
        assert_eq!(line, "▄▀ idle hello");
        assert!(!line.contains('\n'));
        let json = render_statusline(
            Expression::Success,
            1,
            "done \"x\"",
            ColorMode::Truecolor,
            true,
        );
        assert!(json.starts_with('{') && json.ends_with('}'));
        assert!(json.contains("\"expression\":\"success\""));
        assert!(json.contains("done \\\"x\\\""));
        assert!(!json.contains('\n'));
    }

    #[test]
    fn ansi_lines_reset_and_count() {
        let lines = render_ansi_lines(
            Expression::Error,
            1,
            ThemeMode::Dark,
            ColorMode::Truecolor,
            false,
        );
        assert_eq!(lines.len(), 5);
        for line in &lines {
            assert!(line.ends_with("\x1b[0m"));
        }
        let mono = render_ansi_lines(Expression::Idle, 0, ThemeMode::Dark, ColorMode::Mono, true);
        assert_eq!(mono.len(), 3);
        for line in &mono {
            assert!(!line.contains('\x1b'));
        }
    }
}

// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! TUI theme palettes aligned with the Desktop palettes.

use ratatui::style::Color;

/// Theme identifiers supported by the TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeId {
    Dark,
    Light,
    TokyoNight,
    CatppuccinMocha,
    GruvboxDark,
    Nord,
    Dracula,
    SolarizedLight,
    System,
}

impl ThemeId {
    /// Parse a theme name (case-insensitive). Unknown names fallback to Dark.
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "light" | "paper light" => Self::Light,
            "tokyo-night" | "tokyonight" | "tokyo_night" => Self::TokyoNight,
            "catppuccin-mocha" | "catppuccin_mocha" | "catppuccin" => Self::CatppuccinMocha,
            "gruvbox-dark" | "gruvbox_dark" | "gruvbox" => Self::GruvboxDark,
            "nord" => Self::Nord,
            "dracula" => Self::Dracula,
            "solarized-light" | "solarized_light" | "solarized" => Self::SolarizedLight,
            "system" => Self::System,
            "dark" | "obsidian dark" | "" => Self::Dark,
            _ => Self::Dark,
        }
    }

    #[must_use]
    pub fn as_name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::TokyoNight => "tokyo-night",
            Self::CatppuccinMocha => "catppuccin-mocha",
            Self::GruvboxDark => "gruvbox-dark",
            Self::Nord => "nord",
            Self::Dracula => "dracula",
            Self::SolarizedLight => "solarized-light",
            Self::System => "system",
        }
    }
}

/// A color palette for the TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    /// Base background/canvas.
    pub canvas: Color,
    /// Panel background.
    pub panel: Color,
    /// Border color.
    pub border: Color,
    /// Primary text.
    pub text: Color,
    /// Muted text.
    pub muted: Color,
    /// Accent.
    pub accent: Color,
    /// Success.
    pub success: Color,
    /// Warning.
    pub warning: Color,
    /// Danger.
    pub danger: Color,
    /// Purple.
    pub purple: Color,
    /// Code block background.
    pub code_bg: Color,
}

impl ThemePalette {
    /// Return the palette for a theme name.
    #[must_use]
    pub fn for_name(name: &str) -> Self {
        match ThemeId::from_name(name) {
            ThemeId::Dark | ThemeId::System => Self::dark(),
            ThemeId::Light => Self::light(),
            ThemeId::TokyoNight => Self::tokyo_night(),
            ThemeId::CatppuccinMocha => Self::catppuccin_mocha(),
            ThemeId::GruvboxDark => Self::gruvbox_dark(),
            ThemeId::Nord => Self::nord(),
            ThemeId::Dracula => Self::dracula(),
            ThemeId::SolarizedLight => Self::solarized_light(),
        }
    }

    /// Whether this theme is light-mode (affects contrast decisions).
    #[must_use]
    pub fn is_light(name: &str) -> bool {
        matches!(
            ThemeId::from_name(name),
            ThemeId::Light | ThemeId::SolarizedLight
        )
    }

    #[must_use]
    pub fn dark() -> Self {
        Self {
            canvas: Color::Rgb(9, 13, 18),
            panel: Color::Rgb(24, 34, 46),
            border: Color::Rgb(111, 129, 153),
            text: Color::Rgb(215, 224, 234),
            muted: Color::Rgb(124, 143, 165),
            accent: Color::Rgb(88, 196, 220),
            success: Color::Rgb(125, 211, 168),
            warning: Color::Rgb(245, 196, 81),
            danger: Color::Rgb(255, 107, 107),
            purple: Color::Rgb(180, 142, 173),
            code_bg: Color::Rgb(16, 24, 34),
        }
    }

    #[must_use]
    pub fn light() -> Self {
        Self {
            canvas: Color::Rgb(247, 248, 250),
            panel: Color::Rgb(255, 255, 255),
            border: Color::Rgb(188, 198, 210),
            text: Color::Rgb(28, 37, 48),
            muted: Color::Rgb(96, 112, 132),
            accent: Color::Rgb(46, 140, 170),
            success: Color::Rgb(46, 140, 90),
            warning: Color::Rgb(190, 140, 30),
            danger: Color::Rgb(200, 60, 60),
            purple: Color::Rgb(130, 90, 170),
            code_bg: Color::Rgb(240, 243, 247),
        }
    }

    #[must_use]
    pub fn tokyo_night() -> Self {
        Self {
            canvas: Color::Rgb(26, 27, 38),
            panel: Color::Rgb(36, 40, 59),
            border: Color::Rgb(86, 95, 137),
            text: Color::Rgb(192, 202, 245),
            muted: Color::Rgb(122, 132, 173),
            accent: Color::Rgb(122, 162, 247),
            success: Color::Rgb(158, 206, 106),
            warning: Color::Rgb(224, 175, 104),
            danger: Color::Rgb(247, 118, 142),
            purple: Color::Rgb(187, 154, 247),
            code_bg: Color::Rgb(29, 32, 47),
        }
    }

    #[must_use]
    pub fn catppuccin_mocha() -> Self {
        Self {
            canvas: Color::Rgb(30, 30, 46),
            panel: Color::Rgb(49, 50, 68),
            border: Color::Rgb(108, 112, 134),
            text: Color::Rgb(205, 214, 244),
            muted: Color::Rgb(166, 173, 200),
            accent: Color::Rgb(137, 180, 250),
            success: Color::Rgb(166, 227, 161),
            warning: Color::Rgb(249, 226, 175),
            danger: Color::Rgb(243, 139, 168),
            purple: Color::Rgb(203, 166, 247),
            code_bg: Color::Rgb(24, 24, 37),
        }
    }

    #[must_use]
    pub fn gruvbox_dark() -> Self {
        Self {
            canvas: Color::Rgb(29, 32, 33),
            panel: Color::Rgb(40, 40, 40),
            border: Color::Rgb(102, 92, 84),
            text: Color::Rgb(235, 219, 178),
            muted: Color::Rgb(168, 153, 132),
            accent: Color::Rgb(131, 165, 152),
            success: Color::Rgb(184, 187, 38),
            warning: Color::Rgb(250, 189, 47),
            danger: Color::Rgb(251, 73, 52),
            purple: Color::Rgb(211, 134, 155),
            code_bg: Color::Rgb(35, 38, 39),
        }
    }

    #[must_use]
    pub fn nord() -> Self {
        Self {
            canvas: Color::Rgb(46, 52, 64),
            panel: Color::Rgb(59, 66, 82),
            border: Color::Rgb(76, 86, 106),
            text: Color::Rgb(236, 239, 244),
            muted: Color::Rgb(163, 190, 213),
            accent: Color::Rgb(136, 192, 208),
            success: Color::Rgb(163, 190, 140),
            warning: Color::Rgb(235, 203, 139),
            danger: Color::Rgb(191, 97, 106),
            purple: Color::Rgb(180, 142, 173),
            code_bg: Color::Rgb(43, 48, 59),
        }
    }

    #[must_use]
    pub fn dracula() -> Self {
        Self {
            canvas: Color::Rgb(40, 42, 54),
            panel: Color::Rgb(68, 71, 90),
            border: Color::Rgb(98, 114, 164),
            text: Color::Rgb(248, 248, 242),
            muted: Color::Rgb(189, 147, 249),
            accent: Color::Rgb(139, 233, 253),
            success: Color::Rgb(80, 250, 123),
            warning: Color::Rgb(241, 250, 140),
            danger: Color::Rgb(255, 85, 85),
            purple: Color::Rgb(189, 147, 249),
            code_bg: Color::Rgb(50, 52, 68),
        }
    }

    #[must_use]
    pub fn solarized_light() -> Self {
        Self {
            canvas: Color::Rgb(253, 246, 227),
            panel: Color::Rgb(238, 232, 213),
            border: Color::Rgb(147, 161, 161),
            text: Color::Rgb(101, 123, 131),
            muted: Color::Rgb(131, 148, 150),
            accent: Color::Rgb(38, 139, 210),
            success: Color::Rgb(133, 153, 0),
            warning: Color::Rgb(181, 137, 0),
            danger: Color::Rgb(220, 50, 47),
            purple: Color::Rgb(108, 113, 196),
            code_bg: Color::Rgb(247, 241, 222),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_for_name_known_and_fallback() {
        assert_eq!(ThemeId::from_name("dark"), ThemeId::Dark);
        assert_eq!(ThemeId::from_name("light"), ThemeId::Light);
        assert_eq!(ThemeId::from_name("tokyo-night"), ThemeId::TokyoNight);
        assert_eq!(
            ThemeId::from_name("catppuccin-mocha"),
            ThemeId::CatppuccinMocha
        );
        assert_eq!(ThemeId::from_name("gruvbox-dark"), ThemeId::GruvboxDark);
        assert_eq!(ThemeId::from_name("nord"), ThemeId::Nord);
        assert_eq!(ThemeId::from_name("dracula"), ThemeId::Dracula);
        assert_eq!(
            ThemeId::from_name("solarized-light"),
            ThemeId::SolarizedLight
        );
        assert_eq!(ThemeId::from_name("system"), ThemeId::System);
        assert_eq!(ThemeId::from_name("unknown"), ThemeId::Dark);
        assert!(ThemePalette::is_light("light"));
        assert!(!ThemePalette::is_light("dark"));
        assert_eq!(ThemePalette::dark().canvas, Color::Rgb(9, 13, 18));
        assert_eq!(ThemeId::from_name("Obsidian Dark"), ThemeId::Dark);
    }
}

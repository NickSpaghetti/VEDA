//! Ghostty Apple System Colors palette matching `DESIGN.md`.
//!
//! Defines plain `opentui::Color` values shared across all `veda-tui` screens
//! with no external token compiler.

use opentui::prelude::Color;

/// Unified Ghostty Apple System Colors surface and trace palette.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    /// Primary canvas background (`#1e1e1e` dark / `#feffff` light).
    pub bg: Color,
    /// Secondary panel background (`#252526` dark / `#f5f5f7` light).
    pub surface_1: Color,
    /// Selected row and modal surface (`#2f2f31` dark / `#eaeaee` light).
    pub surface_2: Color,
    /// Active pane header and selection surface (`#3f638b` dark / `#abd8ff` light).
    pub surface_active: Color,
    /// Primary accent color (`#0a84ff` dark / `#0869cb` light).
    pub accent: Color,
    /// Primary foreground text (`#ffffff` dark / `#1a1a1a` light).
    pub text: Color,
    /// Secondary muted text (`#98989d` dark / `#5c5c60` light).
    pub text_2: Color,
    /// Dim metadata and hints (`#6e6e73` dark / `#8e8e93` light).
    pub text_3: Color,
    /// Fuel-trim / warning trace (`#cdac08` dark / `#b58900` light).
    pub c_trim: Color,
    /// Intake MAP / blue trace (`#479ec2` dark / `#0869cb` light).
    pub c_map: Color,
    /// Lambda / green trace (`#26a439`).
    pub c_lam: Color,
    /// Fuel rail pressure / purple trace (`#9647bf`).
    pub c_frp: Color,
}

impl Palette {
    /// Returns the default Ghostty Apple System Colors Dark palette from `DESIGN.md`.
    #[must_use]
    pub const fn apple_dark() -> Self {
        Self {
            bg: Color::rgb(0x1e, 0x1e, 0x1e),
            surface_1: Color::rgb(0x25, 0x25, 0x26),
            surface_2: Color::rgb(0x2f, 0x2f, 0x31),
            surface_active: Color::rgb(0x3f, 0x63, 0x8b),
            accent: Color::rgb(0x0a, 0x84, 0xff),
            text: Color::rgb(0xff, 0xff, 0xff),
            text_2: Color::rgb(0x98, 0x98, 0x9d),
            text_3: Color::rgb(0x6e, 0x6e, 0x73),
            c_trim: Color::rgb(0xcd, 0xac, 0x08),
            c_map: Color::rgb(0x47, 0x9e, 0xc2),
            c_lam: Color::rgb(0x26, 0xa4, 0x39),
            c_frp: Color::rgb(0x96, 0x47, 0xbf),
        }
    }

    /// Returns the Ghostty Apple System Colors Light palette from `DESIGN.md`.
    #[must_use]
    pub const fn apple_light() -> Self {
        Self {
            bg: Color::rgb(0xfe, 0xff, 0xff),
            surface_1: Color::rgb(0xf5, 0xf5, 0xf7),
            surface_2: Color::rgb(0xea, 0xea, 0xee),
            surface_active: Color::rgb(0xab, 0xd8, 0xff),
            accent: Color::rgb(0x08, 0x69, 0xcb),
            text: Color::rgb(0x1a, 0x1a, 0x1a),
            text_2: Color::rgb(0x5c, 0x5c, 0x60),
            text_3: Color::rgb(0x8e, 0x8e, 0x93),
            c_trim: Color::rgb(0xb5, 0x89, 0x00),
            c_map: Color::rgb(0x08, 0x69, 0xcb),
            c_lam: Color::rgb(0x26, 0xa4, 0x39),
            c_frp: Color::rgb(0x96, 0x47, 0xbf),
        }
    }

    /// Returns the trace color for lane slot `0..4`.
    pub const fn trace_color(self, slot: usize) -> Color {
        match slot % 4 {
            0 => self.c_trim,
            1 => self.c_map,
            2 => self.c_lam,
            _ => self.c_frp,
        }
    }
}

impl Default for Palette {
    fn default() -> Self {
        Self::apple_dark()
    }
}

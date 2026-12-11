//! Studio Dark color palette matching `DESIGN.md`.
//!
//! Defines plain `opentui::Color` values shared across all `veda-tui` screens
//! with no external token compiler.

use opentui::prelude::Color;

/// Unified Studio Dark surface and desaturated Okabe-Ito trace palette.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    /// Primary canvas background (`#111113`).
    pub bg: Color,
    /// Secondary panel background (`#17171a`).
    pub surface_1: Color,
    /// Selected row and summary surface (`#202024`).
    pub surface_2: Color,
    /// Active toggle or header surface (`#2c2c33`).
    pub surface_active: Color,
    /// Primary foreground text (`#e8e8ec`).
    pub text: Color,
    /// Secondary muted text (`#9898a3`).
    pub text_2: Color,
    /// Dim metadata and hints (`#64646f`).
    pub text_3: Color,
    /// Desaturated amber trace / warning (`#cfa058`).
    pub c_trim: Color,
    /// Desaturated steel-blue trace (`#6e9fc2`).
    pub c_map: Color,
    /// Desaturated sage trace (`#63a38a`).
    pub c_lam: Color,
    /// Desaturated mauve trace (`#a8829b`).
    pub c_frp: Color,
}

impl Palette {
    /// Returns the default Studio Dark palette from `DESIGN.md`.
    #[must_use]
    pub const fn studio_dark() -> Self {
        Self {
            bg: Color::rgb(0x11, 0x11, 0x13),
            surface_1: Color::rgb(0x17, 0x17, 0x1a),
            surface_2: Color::rgb(0x20, 0x20, 0x24),
            surface_active: Color::rgb(0x2c, 0x2c, 0x33),
            text: Color::rgb(0xe8, 0xe8, 0xec),
            text_2: Color::rgb(0x98, 0x98, 0xa3),
            text_3: Color::rgb(0x64, 0x64, 0x6f),
            c_trim: Color::rgb(0xcf, 0xa0, 0x58),
            c_map: Color::rgb(0x6e, 0x9f, 0xc2),
            c_lam: Color::rgb(0x63, 0xa3, 0x8a),
            c_frp: Color::rgb(0xa8, 0x82, 0x9b),
        }
    }
}

impl Default for Palette {
    fn default() -> Self {
        Self::studio_dark()
    }
}

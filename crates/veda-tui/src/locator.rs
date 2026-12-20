//! Native `OpenTUI` Wiring and Circuit Locator canvas and table helpers.
//!
//! Renders declarative [`veda_core::schematics::SchematicDiagram`] sheets onto
//! a `TrueColor` `Custom<SchematicCanvas>` widget with orthogonal wire traces,
//! role-colored component housings, active pin highlights, and What-If fault
//! banners alongside an interactive multimeter probe table.

use opentui::prelude::*;
use veda_core::schematics::{ComponentKind, SchematicDiagram, SchematicPin, WireRole};

use crate::app::Register;
use crate::palette::Palette;
use crate::render::{sanitize_for_terminal, truncate_ascii};

/// Power and fault alert red matching `WireRole::Battery12V`.
const ALERT_RED: Color = Color::rgb(0xe5, 0x48, 0x4d);

/// Neutral ground gray matching `WireRole::SensorGround` and `ChassisGround`.
const GROUND_GRAY: Color = Color::rgb(0x8b, 0x90, 0x9d);

/// Custom `OpenTUI` component that paints a 2D automotive wiring schematic.
#[derive(Debug, Clone)]
pub struct SchematicCanvas {
    diagram: SchematicDiagram,
    selected_pin: usize,
    selected_fault: usize,
    register: Register,
    palette: Palette,
}

impl SchematicCanvas {
    /// Creates a new [`SchematicCanvas`] for `diagram` using `palette`.
    #[must_use]
    pub fn new(diagram: SchematicDiagram, register: Register, palette: Palette) -> Self {
        Self {
            diagram,
            selected_pin: 0,
            selected_fault: 0,
            register,
            palette,
        }
    }

    /// Replaces the displayed schematic, pin highlight, fault scenario, and register.
    pub fn sync(
        &mut self,
        diagram: &SchematicDiagram,
        selected_pin: usize,
        selected_fault: usize,
        register: Register,
        palette: Palette,
    ) {
        if self.diagram.slug != diagram.slug {
            self.diagram = diagram.clone();
        }
        self.selected_pin = selected_pin;
        self.selected_fault = selected_fault;
        self.register = register;
        self.palette = palette;
    }

    fn paint_fault_banner(&self, painter: &mut Painter<'_>, width: u32) {
        painter.fill(0, 0, width, 1, self.palette.surface_2);
        let Some(fault) = self.diagram.fault_outcomes.get(self.selected_fault) else {
            return;
        };
        let fg = fault_severity_color(&fault.status_code, &fault.status_label, self.palette);
        let label = match self.register {
            Register::Plain => &fault.label_plain,
            Register::Tech => &fault.label_technical,
        };
        let total = self.diagram.fault_outcomes.len();
        let idx = self.selected_fault + 1;
        let banner = format!(
            " [{}] {} | {} | {} [{idx}/{total}]",
            sanitize_for_terminal(&fault.status_code),
            sanitize_for_terminal(&fault.status_label),
            sanitize_for_terminal(&fault.badge),
            sanitize_for_terminal(label),
        );
        let max_w = usize::try_from(width).unwrap_or(0);
        let clipped = truncate_ascii(&banner, max_w);
        painter.text(
            0,
            0,
            &clipped,
            Style::new().fg(fg).bg(self.palette.surface_2).bold(),
        );
    }

    fn paint_wires(&self, painter: &mut Painter<'_>, mapper: CanvasMapper) {
        let selected_wire_id = self
            .diagram
            .pins
            .get(self.selected_pin)
            .map(|p| p.wire_id.as_str());
        let fault_wire_id = self
            .diagram
            .fault_outcomes
            .get(self.selected_fault)
            .filter(|f| f.status_code != "OK")
            .map(|f| f.highlighted_wire_id.as_str());

        for wire in &self.diagram.wires {
            let is_pin_wire = selected_wire_id == Some(wire.id.as_str());
            let is_fault_wire = fault_wire_id == Some(wire.id.as_str());
            let color = if is_fault_wire {
                ALERT_RED
            } else {
                wire_role_color(wire.role, self.palette)
            };
            let heavy = is_pin_wire || is_fault_wire;
            let base_style = Style::new().fg(color).bg(self.palette.bg);
            let style = if heavy { base_style.bold() } else { base_style };

            let pts: Vec<(i32, i32)> = wire
                .points
                .iter()
                .map(|pt| (mapper.x(pt[0]), mapper.y(pt[1])))
                .collect();

            for seg in pts.windows(2) {
                paint_orthogonal_segment(painter, seg[0], seg[1], heavy, style);
            }
            for corner in pts.windows(3) {
                let ch = corner_glyph(corner[0], corner[1], corner[2], heavy);
                painter.cell(corner[1].0, corner[1].1, ch, style);
            }

            let raw_label = match self.register {
                Register::Plain => &wire.label_plain,
                Register::Tech => &wire.label_technical,
            };
            let clean = sanitize_for_terminal(raw_label);
            let lx = mapper.x(wire.label_pos[0]);
            let mut ly = mapper.y(wire.label_pos[1]);
            if pts.iter().any(|&(_, py)| py == ly) && ly > 2 {
                ly -= 1;
            }
            let max_label_w = usize::try_from((mapper.max_x - lx).max(0)).unwrap_or(0);
            let label_text = if is_pin_wire {
                truncate_ascii(&format!("> {clean}"), max_label_w.min(34))
            } else {
                truncate_ascii(&clean, max_label_w.min(34))
            };
            painter.text(lx, ly, &label_text, style);
        }
    }

    fn paint_components(&self, painter: &mut Painter<'_>, mapper: CanvasMapper) {
        for comp in &self.diagram.components {
            let x0 = mapper.x(comp.x);
            let y0 = mapper.y(comp.y);
            let x1 = mapper.x(comp.x + comp.w).max(x0 + 5).min(mapper.max_x);
            let y1 = mapper.y(comp.y + comp.h).max(y0 + 2).min(mapper.max_y);
            let bw = u32::try_from((x1 - x0 + 1).max(1)).unwrap_or(1);
            let bh = u32::try_from((y1 - y0 + 1).max(1)).unwrap_or(1);

            painter.fill(x0, y0, bw, bh, self.palette.surface_1);
            let border_color = component_kind_color(comp.kind, self.palette);
            let border_style = Style::new().fg(border_color).bg(self.palette.surface_1);
            paint_box_outline(painter, x0, y0, x1, y1, border_style);

            let inner_w = usize::try_from((x1 - x0 - 1).max(0)).unwrap_or(0);
            if inner_w == 0 {
                continue;
            }

            let title = match self.register {
                Register::Plain => &comp.title_plain,
                Register::Tech => &comp.title_technical,
            };
            let subtitle = match self.register {
                Register::Plain => &comp.subtitle_plain,
                Register::Tech => &comp.subtitle_technical,
            };

            let title_clipped = truncate_ascii(&sanitize_for_terminal(title), inner_w);
            painter.text(
                x0 + 1,
                y0 + 1,
                &title_clipped,
                Style::new()
                    .fg(self.palette.text)
                    .bg(self.palette.surface_1)
                    .bold(),
            );

            if y0 + 2 < y1 {
                let sub_clipped = truncate_ascii(&sanitize_for_terminal(subtitle), inner_w);
                painter.text(
                    x0 + 1,
                    y0 + 2,
                    &sub_clipped,
                    Style::new()
                        .fg(self.palette.text_2)
                        .bg(self.palette.surface_1),
                );
            }
        }
    }

    fn paint_pins(&self, painter: &mut Painter<'_>, mapper: CanvasMapper) {
        for (idx, pin) in self.diagram.pins.iter().enumerate() {
            let px = mapper.x(pin.x);
            let py = mapper.y(pin.y);
            let is_selected = idx == self.selected_pin;
            let wire_color = self
                .diagram
                .wires
                .iter()
                .find(|w| w.id == pin.wire_id)
                .map_or(self.palette.accent, |w| {
                    wire_role_color(w.role, self.palette)
                });
            let badge = format!("[{}]", sanitize_for_terminal(&pin.number));
            let badge_w = i32::try_from(badge.len()).unwrap_or(3);
            let draw_x = px
                .saturating_sub(1)
                .min(mapper.max_x.saturating_sub(badge_w));
            let style = if is_selected {
                Style::new()
                    .fg(self.palette.bg)
                    .bg(self.palette.accent)
                    .bold()
            } else {
                Style::new()
                    .fg(wire_color)
                    .bg(self.palette.surface_2)
                    .bold()
            };
            painter.text(draw_x.max(0), py, &badge, style);
        }
    }
}

impl Component for SchematicCanvas {
    fn paint(&self, painter: &mut Painter<'_>) {
        let (w, h) = painter.size();
        if w < 8 || h < 4 {
            return;
        }
        painter.fill(0, 0, w, h, self.palette.bg);
        self.paint_fault_banner(painter, w);

        let mapper = CanvasMapper::new(self.diagram.view_box_w, self.diagram.view_box_h, w, h);
        self.paint_wires(painter, mapper);
        self.paint_components(painter, mapper);
        self.paint_pins(painter, mapper);
    }
}

#[derive(Debug, Clone, Copy)]
struct CanvasMapper {
    view_w: i32,
    view_h: i32,
    max_x: i32,
    max_y: i32,
    draw_h: i32,
}

impl CanvasMapper {
    fn new(view_box_w: i32, view_box_h: i32, cols: u32, rows: u32) -> Self {
        let max_x = i32::try_from(cols.saturating_sub(1)).unwrap_or(1).max(1);
        let max_y = i32::try_from(rows.saturating_sub(1)).unwrap_or(2).max(2);
        let draw_h = (max_y - 1).max(1);
        Self {
            view_w: view_box_w.max(1),
            view_h: view_box_h.max(1),
            max_x,
            max_y,
            draw_h,
        }
    }

    fn x(self, svg_x: i32) -> i32 {
        let clamped = svg_x.clamp(0, self.view_w);
        let num = i64::from(clamped) * i64::from(self.max_x);
        let scaled = num / i64::from(self.view_w);
        i32::try_from(scaled).unwrap_or(0).clamp(0, self.max_x)
    }

    fn y(self, svg_y: i32) -> i32 {
        let clamped = svg_y.clamp(0, self.view_h);
        let num = i64::from(clamped) * i64::from(self.draw_h);
        let scaled = 1 + num / i64::from(self.view_h);
        i32::try_from(scaled).unwrap_or(1).clamp(1, self.max_y)
    }
}

fn paint_orthogonal_segment(
    painter: &mut Painter<'_>,
    a: (i32, i32),
    b: (i32, i32),
    heavy: bool,
    style: Style,
) {
    let h_char = if heavy { '━' } else { '─' };
    let v_char = if heavy { '┃' } else { '│' };
    if a.1 == b.1 {
        let start = a.0.min(b.0);
        let end = a.0.max(b.0);
        for x in start..=end {
            painter.cell(x, a.1, h_char, style);
        }
    } else if a.0 == b.0 {
        let start = a.1.min(b.1);
        let end = a.1.max(b.1);
        for y in start..=end {
            painter.cell(a.0, y, v_char, style);
        }
    } else {
        let mid = (b.0, a.1);
        paint_orthogonal_segment(painter, a, mid, heavy, style);
        paint_orthogonal_segment(painter, mid, b, heavy, style);
    }
}

fn corner_glyph(prev: (i32, i32), cur: (i32, i32), next: (i32, i32), heavy: bool) -> char {
    let dx1 = (prev.0 - cur.0).signum();
    let dy1 = (prev.1 - cur.1).signum();
    let dx2 = (next.0 - cur.0).signum();
    let dy2 = (next.1 - cur.1).signum();
    let left = dx1 < 0 || dx2 < 0;
    let right = dx1 > 0 || dx2 > 0;
    let up = dy1 < 0 || dy2 < 0;
    let down = dy1 > 0 || dy2 > 0;
    match (left, right, up, down, heavy) {
        (false, true, false, true, false) => '┌',
        (false, true, false, true, true) => '┏',
        (true, false, false, true, false) => '┐',
        (true, false, false, true, true) => '┓',
        (false, true, true, false, false) => '└',
        (false, true, true, false, true) => '┗',
        (true, false, true, false, false) => '┘',
        (true, false, true, false, true) => '┛',
        (_, _, _, _, false) => '┼',
        (_, _, _, _, true) => '╋',
    }
}

fn paint_box_outline(painter: &mut Painter<'_>, x0: i32, y0: i32, x1: i32, y1: i32, style: Style) {
    painter.cell(x0, y0, '┌', style);
    painter.cell(x1, y0, '┐', style);
    painter.cell(x0, y1, '└', style);
    painter.cell(x1, y1, '┘', style);
    for x in (x0 + 1)..x1 {
        painter.cell(x, y0, '─', style);
        painter.cell(x, y1, '─', style);
    }
    for y in (y0 + 1)..y1 {
        painter.cell(x0, y, '│', style);
        painter.cell(x1, y, '│', style);
    }
}

/// Maps a [`WireRole`] to its `TrueColor` value in the active [`Palette`].
pub const fn wire_role_color(role: WireRole, palette: Palette) -> Color {
    match role {
        WireRole::Battery12V | WireRole::Ignition12V => ALERT_RED,
        WireRole::Ref5V | WireRole::CanHigh => palette.c_map,
        WireRole::SignalAnalog => palette.c_lam,
        WireRole::SignalPwm | WireRole::CanLow => palette.c_trim,
        WireRole::SignalAcVr | WireRole::LinBus => palette.c_frp,
        WireRole::SensorGround | WireRole::ChassisGround => GROUND_GRAY,
    }
}

/// Maps a [`ComponentKind`] to its `TrueColor` housing accent in `palette`.
pub const fn component_kind_color(kind: ComponentKind, palette: Palette) -> Color {
    match kind {
        ComponentKind::Ecu => palette.accent,
        ComponentKind::Sensor => palette.c_map,
        ComponentKind::Actuator => palette.c_trim,
        ComponentKind::Fuse | ComponentKind::Relay => ALERT_RED,
        ComponentKind::Connector => palette.c_frp,
        ComponentKind::Splice | ComponentKind::GroundPoint => palette.text_2,
    }
}

/// Maps a fault outcome status to its `TrueColor` severity indicator in `palette`.
pub fn fault_severity_color(status_code: &str, status_label: &str, palette: Palette) -> Color {
    if status_code == "OK" {
        palette.c_lam
    } else if status_label.eq_ignore_ascii_case("Stop Driving") {
        ALERT_RED
    } else {
        palette.c_trim
    }
}

/// Builds the column definitions for the locator multimeter probe table.
#[must_use]
pub fn pin_table_columns(register: Register) -> Vec<Column> {
    match register {
        Register::Tech => vec![
            Column::new("Pin").width(ColumnWidth::Cells(5)),
            Column::new("Circuit").width(ColumnWidth::Fill(1.6)),
            Column::new("Wire").width(ColumnWidth::Cells(7)),
            Column::new("KOEO").width(ColumnWidth::Fill(1.3)),
            Column::new("KOER").width(ColumnWidth::Fill(1.5)),
            Column::new("Key-Off").width(ColumnWidth::Fill(1.5)),
        ],
        Register::Plain => vec![
            Column::new("Pin").width(ColumnWidth::Cells(5)),
            Column::new("Circuit").width(ColumnWidth::Fill(1.6)),
            Column::new("Wire Color").width(ColumnWidth::Cells(10)),
            Column::new("Key On Engine Off").width(ColumnWidth::Fill(1.3)),
            Column::new("Engine Running").width(ColumnWidth::Fill(1.5)),
            Column::new("Key Off Resistance").width(ColumnWidth::Fill(1.5)),
        ],
    }
}

/// Formats all probe pins of `diagram` into rows for the locator [`Table`].
#[must_use]
pub fn pin_table_rows(diagram: &SchematicDiagram, register: Register) -> Vec<Vec<String>> {
    diagram
        .pins
        .iter()
        .map(|pin| format_pin_row(diagram, pin, register))
        .collect()
}

fn format_pin_row(
    diagram: &SchematicDiagram,
    pin: &SchematicPin,
    register: Register,
) -> Vec<String> {
    let wire_color = diagram
        .wires
        .iter()
        .find(|w| w.id == pin.wire_id)
        .map_or("-", |w| w.wire_color.as_str());
    let circuit = match register {
        Register::Plain => &pin.label_plain,
        Register::Tech => &pin.label_technical,
    };
    vec![
        sanitize_for_terminal(&pin.number),
        sanitize_for_terminal(circuit),
        sanitize_for_terminal(wire_color),
        sanitize_for_terminal(&pin.koeo_expected),
        sanitize_for_terminal(&pin.koer_expected),
        sanitize_for_terminal(&pin.resistance_key_off),
    ]
}

/// Builds the compact tab labels for all schematic circuits in `diagrams`.
#[must_use]
pub fn circuit_tab_options(diagrams: &[SchematicDiagram]) -> Vec<SelectOption> {
    diagrams
        .iter()
        .enumerate()
        .map(|(idx, d)| {
            let label = format!("{:02} {}", idx + 1, d.slug);
            SelectOption::new(label, &d.title_technical)
        })
        .collect()
}

/// Formats the What-If fault guidance bar for the active fault on `diagram`.
#[must_use]
pub fn format_fault_guidance(
    diagram: &SchematicDiagram,
    selected_fault: usize,
    register: Register,
    max_width: usize,
) -> String {
    let Some(fault) = diagram.fault_outcomes.get(selected_fault) else {
        return " No fault scenarios available".to_owned();
    };
    let guidance = match register {
        Register::Plain => &fault.guidance_plain,
        Register::Tech => &fault.guidance_technical,
    };
    let prefix = match register {
        Register::Plain => "What-If Guidance",
        Register::Tech => "FAULT",
    };
    let line = format!(" {prefix} [f next]: {}", sanitize_for_terminal(guidance));
    truncate_ascii(&line, max_width)
}

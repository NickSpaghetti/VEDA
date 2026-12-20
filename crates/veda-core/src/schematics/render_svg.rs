//! Pure-Rust theme-native SVG renderer for declarative wiring schematics.
//!
//! Emits flat, matte `<svg>` markup styled with VEDA CSS custom properties,
//! zero gradients, zero glow filters, and zero hairline card borders.

use std::fmt::Write;

use super::{ComponentKind, SchematicComponent, SchematicDiagram, SchematicPin, SchematicWire};

/// Renders a [`SchematicDiagram`] as a theme-native SVG string.
///
/// When `technical` is `false`, all sheet headers, component titles, wire
/// callouts, and pin labels use the Plain English register with zero
/// abbreviations. When `technical` is `true`, concise Shop Tech labels are
/// rendered instead.
#[must_use]
pub fn render_svg(diagram: &SchematicDiagram, technical: bool) -> String {
    let mut out = String::with_capacity(4096);
    let title = if technical {
        diagram.title_technical.as_str()
    } else {
        diagram.title_plain.as_str()
    };
    let sheet_label = if technical {
        diagram.sheet_label_technical.as_str()
    } else {
        diagram.sheet_label_plain.as_str()
    };
    let w = diagram.view_box_w;
    let h = diagram.view_box_h;

    let _ = write!(
        out,
        "<svg id=\"wiring-svg\" class=\"loc-wiring-svg\" viewBox=\"0 0 {w} {h}\" role=\"img\" aria-label=\"{}\">",
        escape_xml(title),
    );
    let _ = write!(
        out,
        "<rect x=\"0\" y=\"0\" width=\"{w}\" height=\"{h}\" rx=\"10\" fill=\"var(--surface-inset)\" />",
    );
    let _ = write!(
        out,
        "<text x=\"20\" y=\"24\" fill=\"var(--text-3)\" font-size=\"10\" font-weight=\"600\" font-family=\"ui-monospace, monospace\">{}</text>",
        escape_xml(sheet_label),
    );

    for component in &diagram.components {
        write_component(&mut out, component, technical);
    }

    for wire in &diagram.wires {
        write_wire(&mut out, wire, technical);
    }

    for pin in &diagram.pins {
        let stroke = wire_stroke_for_pin(diagram, &pin.wire_id);
        write_pin(&mut out, pin, stroke, technical);
    }

    out.push_str("</svg>");
    out
}

fn write_component(out: &mut String, component: &SchematicComponent, technical: bool) {
    let id = escape_xml(&component.id);
    let kind_slug = component_kind_slug(component.kind);
    let fill = match component.kind {
        ComponentKind::Ecu => "var(--island)",
        ComponentKind::Sensor
        | ComponentKind::Actuator
        | ComponentKind::Fuse
        | ComponentKind::Relay
        | ComponentKind::Splice
        | ComponentKind::GroundPoint
        | ComponentKind::Connector => "var(--island-muted)",
    };
    let title = if technical {
        component.title_technical.as_str()
    } else {
        component.title_plain.as_str()
    };
    let subtitle = if technical {
        component.subtitle_technical.as_str()
    } else {
        component.subtitle_plain.as_str()
    };
    let x = component.x;
    let y = component.y;
    let w = component.w;
    let h = component.h;
    let title_x = x + 14;
    let title_y = y + 22;
    let sub_y = y + 38;

    let _ = write!(
        out,
        "<g class=\"schematic-component\" data-component=\"{id}\" data-kind=\"{kind_slug}\">",
    );
    let _ = write!(
        out,
        "<rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" rx=\"8\" fill=\"{fill}\" />",
    );
    let _ = write!(
        out,
        "<text x=\"{title_x}\" y=\"{title_y}\" fill=\"var(--text)\" font-size=\"11\" font-weight=\"700\">{}</text>",
        escape_xml(title),
    );
    let _ = write!(
        out,
        "<text x=\"{title_x}\" y=\"{sub_y}\" fill=\"var(--text-3)\" font-size=\"9.5\" font-family=\"ui-monospace, monospace\">{}</text>",
        escape_xml(subtitle),
    );

    if component.kind == ComponentKind::GroundPoint {
        let gx = x + w - 24;
        let gy = y + (h / 2) - 4;
        let gy1 = gy + 8;
        let gy2 = gy + 13;
        let gy3 = gy + 18;
        let _ = write!(
            out,
            "<path d=\"M {gx} {gy} V {gy1} M {} {gy1} H {} M {} {gy2} H {} M {} {gy3} H {}\" fill=\"none\" stroke=\"var(--text-3)\" stroke-width=\"1.6\" stroke-linecap=\"round\" />",
            gx - 10,
            gx + 10,
            gx - 6,
            gx + 6,
            gx - 3,
            gx + 3,
        );
    }

    out.push_str("</g>");
}

fn write_wire(out: &mut String, wire: &SchematicWire, technical: bool) {
    let id = escape_xml(&wire.id);
    let path_data = build_path_data(&wire.points);
    if path_data.is_empty() {
        return;
    }
    let stroke = wire.role.css_color();
    let label = if technical {
        wire.label_technical.as_str()
    } else {
        wire.label_plain.as_str()
    };
    let lx = wire.label_pos[0];
    let ly = wire.label_pos[1];

    let _ = write!(out, "<g class=\"schematic-wire\" data-wire=\"{id}\">");
    let _ = write!(
        out,
        "<path class=\"wire-hit\" data-wire=\"{id}\" d=\"{path_data}\" fill=\"none\" stroke=\"transparent\" stroke-width=\"14\" stroke-linecap=\"round\" stroke-linejoin=\"round\" />",
    );
    let _ = write!(
        out,
        "<path class=\"wire-base\" data-wire=\"{id}\" d=\"{path_data}\" fill=\"none\" stroke=\"{stroke}\" stroke-width=\"3\" stroke-linecap=\"round\" stroke-linejoin=\"round\" />",
    );
    let _ = write!(
        out,
        "<path class=\"wire-flow\" data-wire=\"{id}\" d=\"{path_data}\" fill=\"none\" stroke=\"#ffffff\" stroke-width=\"1.5\" stroke-dasharray=\"6 10\" stroke-linecap=\"round\" stroke-linejoin=\"round\" />",
    );
    let _ = write!(
        out,
        "<text x=\"{lx}\" y=\"{ly}\" fill=\"var(--text-2)\" font-size=\"9.5\" font-family=\"ui-monospace, monospace\">{}</text>",
        escape_xml(label),
    );
    out.push_str("</g>");
}

fn write_pin(out: &mut String, pin: &SchematicPin, stroke: &str, technical: bool) {
    let id = escape_xml(&pin.id);
    let wire_id = escape_xml(&pin.wire_id);
    let number = escape_xml(&pin.number);
    let aria_label = if technical {
        escape_xml(&pin.label_technical)
    } else {
        escape_xml(&pin.label_plain)
    };
    let cx = pin.x;
    let cy = pin.y;

    let _ = write!(
        out,
        "<g class=\"pin-node\" data-wire=\"{wire_id}\" data-pin=\"{id}\" tabindex=\"0\" role=\"button\" aria-label=\"{aria_label}\">",
    );
    let _ = write!(
        out,
        "<circle cx=\"{cx}\" cy=\"{cy}\" r=\"9\" fill=\"var(--island)\" stroke=\"{stroke}\" stroke-width=\"2\" />",
    );
    let _ = write!(
        out,
        "<text x=\"{cx}\" y=\"{cy}\" text-anchor=\"middle\" dominant-baseline=\"central\" fill=\"var(--text)\" font-size=\"8.5\" font-weight=\"600\" font-family=\"ui-monospace, monospace\">{number}</text>",
    );
    out.push_str("</g>");
}

fn wire_stroke_for_pin(diagram: &SchematicDiagram, wire_id: &str) -> &'static str {
    diagram
        .wires
        .iter()
        .find(|wire| wire.id == wire_id)
        .map_or("#8b909d", |wire| wire.role.css_color())
}

fn component_kind_slug(kind: ComponentKind) -> &'static str {
    match kind {
        ComponentKind::Ecu => "ecu",
        ComponentKind::Sensor => "sensor",
        ComponentKind::Actuator => "actuator",
        ComponentKind::Fuse => "fuse",
        ComponentKind::Relay => "relay",
        ComponentKind::Splice => "splice",
        ComponentKind::GroundPoint => "ground_point",
        ComponentKind::Connector => "connector",
    }
}

fn build_path_data(points: &[[i32; 2]]) -> String {
    let Some(first) = points.first() else {
        return String::new();
    };
    let mut path = String::with_capacity(points.len() * 12);
    let _ = write!(path, "M {} {}", first[0], first[1]);
    for pt in &points[1..] {
        let _ = write!(path, " L {} {}", pt[0], pt[1]);
    }
    path
}

fn escape_xml(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    escaped
}

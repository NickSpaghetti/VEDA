# FooBar E85 Blend Advisor (Example Tier-2 WASM UI Plugin)

This example demonstrates how a single self-contained `.wasm` file can contribute:

1. A **Right Tool Rail sidebar panel** (`[[ui_panels]]`)
2. A **Left Navigation Sidebar full page** (`[[ui_pages]]`)

using the typed Rust fluent builder in `veda_core::plugin_ui::Panel` without hand-writing JSON, HTML, CSS, or any custom DSL.

## What a Plugin Author Writes in Rust

```rust
use veda_core::plugin_ui::{BadgeTone, Panel};

pub fn render_panel() -> Panel {
    Panel::new("E85 Blend Advisor")
        .subtitle("Target E50 mix for a 12 gallon tank")
        .stat("Target Mix", "E50", BadgeTone::Accent)
        .text("Add 6.4 gallons of E85 and 5.6 gallons of 93 octane E10 pump gas.")
        .divider()
        .input("target_e", "Target Ethanol Percent", "50", "50")
        .button("recalculate", "Recalculate Mix")
        .table(
            ["Fuel", "Gallons"],
            vec![
                vec!["E85 (85%)".to_owned(), "6.4".to_owned()],
                vec!["Pump E10 (10%)".to_owned(), "5.6".to_owned()],
            ],
        )
}
```

## Installing in VEDA

1. Open **Settings -> Plugins -> Install Tier-2 WASM Plugin**.
2. Upload `foobar-e85-blend.wasm` (the manifest is already embedded inside its `"veda_manifest"` custom section).
3. Click the new **E85 Blend** icon in the Right Tool Rail or **E85 Blend Sheet** under **Plugins** in the Left Navigation Sidebar.

## Packing Your Own `.wasm`

```bash
veda plugin pack --manifest veda-plugin.toml --wasm target/wasm32-wasip1/release/my_plugin.wasm --out my-plugin.wasm
```

# FooBar E85 Blend Advisor (Rust `veda-plugin-sdk` Example)

This example is a real, interactive Tier-2 WASM plugin written in zero-`unsafe` Rust using the standalone `veda-plugin-sdk` crate. It contributes:

1. A **Right Tool Rail sidebar panel** (`[[ui_panels]]` with `icon = "fuel"`)
2. A **Left Navigation Sidebar full page** (`[[ui_pages]]`)

## Build and Pack

```bash
rustup target add wasm32-wasip1
cargo build --release --target wasm32-wasip1
veda plugin pack veda-plugin.toml target/wasm32-wasip1/release/foobar-e85-blend.wasm -o foobar-e85-blend.wasm
```

## Installing in VEDA

1. Open **Settings -> Plugins -> Install BYOP WASM Plugin (.wasm)**.
2. Upload `foobar-e85-blend.wasm` (its manifest is embedded inside the `"veda_manifest"` custom section).
3. Click the **gas can** icon on the Right Tool Rail or **Plugins -> E85 Blend Sheet** in the Left Sidebar.

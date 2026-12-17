# FooBar Motors Tier-2 WASM Plugin Example

This example demonstrates VEDA's **WASI `stdin` -> `stdout` JSON** plugin protocol.
Because VEDA communicates over standard WASI `stdin` and `stdout`, you can write plugins in **Rust, Go, C#, Swift, TypeScript, Zig, or Python** with **zero `unsafe` code**.

## Protocol Contract

1. VEDA starts your WASI `_start` entrypoint in an ephemeral `wasmi` sandbox and writes one JSON envelope to `stdin`:
   ```json
   {
     "hook": "vin_enrich",
     "input": {
       "masked_vin_17": "FB100000000000000",
       "wmi": "FB1",
       "make": "FooBar Motors",
       "model_year": 2024
     }
   }
   ```
2. Your plugin reads `stdin`, writes one JSON response to `stdout`, and exits with code `0`:
   ```json
   {
     "model": "Baz 2.0T",
     "trim": "Sport",
     "aspiration": "turbo",
     "fuel_type": "gasoline"
   }
   ```
3. VEDA immediately drops the `wasmi` store (0 MB idle RAM) and records exact peak linear memory, CPU fuel consumed, and latency into **Aspire** and `veda plugin bench`.

## Benchmark & Verify Locally

```bash
veda plugin verify examples/wasm-plugins/foobar-vin-enricher/veda-plugin.toml
veda plugin bench examples/wasm-plugins/foobar-vin-enricher/foobar-vin-enricher.wasm \
  --hook vin_enrich \
  --input '{"wmi":"FB1","masked_vin_17":"FB100000000000000"}'
```

## Starter Code in Pure Safe Rust (`wasm32-wasip1`)

```rust
#![forbid(unsafe_code)]

use std::io::{self, Read, Write};

fn main() {
    let mut input = String::new();
    let _ = io::stdin().read_to_string(&mut input);
    let out = r#"{"model":"Baz 2.0T","trim":"Sport","aspiration":"turbo","fuel_type":"gasoline"}"#;
    let _ = io::stdout().write_all(out.as_bytes());
}
```

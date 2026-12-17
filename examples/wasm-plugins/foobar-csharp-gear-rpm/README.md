# FooBar C# Gear Speed Estimator (Zero-Unsafe C# WASI Example)

This example demonstrates writing a VEDA Tier-2 WASM UI plugin in **pure, zero-`unsafe` C#** (`<AllowUnsafeBlocks>false</AllowUnsafeBlocks>`) using a fluent `VedaPanel` builder (`VedaPanel.cs`) that emits VEDA's schema v1 JSON over WASI Preview 1 `stdin` -> `stdout`.

## Build and Pack (.NET WASI)

```bash
dotnet workload install wasi-experimental
dotnet build -c Release
veda plugin pack veda-plugin.toml bin/Release/net8.0/wasi-wasm/AppBundle/FooBarGearRpm.wasm -o foobar-csharp-gear-rpm.wasm
```

## Installing in VEDA

1. In **Settings -> Plugins**, enable **Allow 3rd-Party WASM Plugins to Exceed Default Memory Cap** if using the full .NET WASI runtime (manifest declares `max_memory_mb = 16`).
2. Upload `foobar-csharp-gear-rpm.wasm` under **Install BYOP WASM Plugin (.wasm)**.

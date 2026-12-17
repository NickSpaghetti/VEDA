# FooBar Go Injector Duty Calculator (Zero-Unsafe Go WASI Example)

This example demonstrates writing a VEDA Tier-2 WASM UI plugin in **pure, zero-`unsafe` Go** using a small fluent `Panel` builder (`vedaui.go`) that emits VEDA's schema v1 JSON over WASI Preview 1 `stdin` -> `stdout`.

## Build and Pack (TinyGo)

```bash
tinygo build -target=wasip1 -opt=z -no-debug -o raw.wasm .
veda plugin pack veda-plugin.toml raw.wasm -o foobar-go-injector-duty.wasm
```

## Installing in VEDA

Upload `foobar-go-injector-duty.wasm` under **Settings -> Plugins -> Install BYOP WASM Plugin (.wasm)**.

# KingPro VCI Setup Wizard (Tier-2 WASM Plugin)

Interactive 5-step setup wizard built on `veda-plugin-sdk` (`wasm32-wasip1`) that guides owners of **KingBolen KingPro / Launch EasyDiag 4** adapters through passive local Layer 1 unlock blob extraction and live raw-CAN verification.

## Secret Boundary

Raw unlock blobs (`21 18 02` and `21 17 00`), raw dongle serials, and raw VINs **never** enter the WASM sandbox, HTML, JSON state, or logs. The VEDA host (`veda-web` / `veda-cli`) extracts and encrypts blobs at rest via `ChaCha20-Poly1305` and injects only safe status metadata (boolean status, byte lengths, firmware version strings, masked serial, live RPM/voltage, masked VIN).

## Build and Pack

```bash
rustup target add wasm32-wasip1
cargo build --release --target wasm32-wasip1
veda plugin pack veda-plugin.toml target/wasm32-wasip1/release/kingpro-setup-wizard.wasm -o kingpro-setup-wizard.wasm
```

## Installing in VEDA

1. Open **Settings -> Plugins -> Install BYOP WASM Plugin (.wasm)**.
2. Upload `kingpro-setup-wizard.wasm`.
3. Open **KingPro VCI Setup** in the Left Navigation Sidebar or click the wrench icon on the Right Tool Rail.

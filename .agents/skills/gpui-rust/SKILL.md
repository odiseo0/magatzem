---
name: gpui-rust
description: Architecture, local-first SQLite discipline, GPUI (Rust) desktop/mobile patterns, and HardwareBridge guidelines for magatzem. Use whenever creating or modifying Rust crates, GPUI views, SQLite storage/outbox logic, Garage media queues, or desktop/mobile native bridges.
---

# Magatzem Rust + GPUI + SQLite Architecture

Follow these rules across the `magatzem` Cargo workspace (`magatzem-core`, `magatzem-storage`, `magatzem-sync`, `magatzem-ui`, `magatzem-desktop`, `magatzem-mobile`). Always pair framework/API work with `docs-first-framework-code`.

## 1. Verify Pre-1.0 GPUI APIs First

- **GPUI** (`gpui`, `gpui-component`, `gpui-mobile`) is pre-1.0 and evolves rapidly. Never write `Render`, `Entity`, `Context`, `Window`, `FocusHandle`, `KeyDownEvent`, or element builder calls from memory.
- Always check the pinned versions/revisions in `Cargo.toml` and `Cargo.lock`, then inspect `https://gpui.rs/docs/` and `docs.rs` before implementing or updating UI code.
- Keep GPUI types isolated inside `magatzem-ui`, `magatzem-desktop`, and `magatzem-mobile`. Never import GPUI into `magatzem-core` or `magatzem-storage`.

## 2. Cargo Workspace Boundaries

| Crate | Owns | Forbidden dependencies |
| :--- | :--- | :--- |
| `magatzem-core` | Pure domain (`item_kind`, stock status, FEFO selection, Multi-UOM math, WhatsApp restock formatter, cycle-count delta rules, `api-v1` DTOs) | GPUI, SQLite, HTTP clients, OS/hardware SDKs |
| `magatzem-storage` | SQLite migrations, `WAL` + `BEGIN IMMEDIATE` writes, `*_view` projections, `sync_outbox`, `local_intents`, `media_cache_queue` | GPUI, HTTP clients |
| `magatzem-sync` | `magatzem-api` HTTPS pull/push, Garage presigned PUT/GET, conflict mapping to «Por revisar» | GPUI, direct PostgreSQL/S3 credentials |
| `magatzem-ui` | Adaptive desktop/mobile GPUI views, state entities, `HardwareBridge` trait | Direct OS/Kotlin/Swift FFI calls |
| `magatzem-desktop` | Desktop runner (DX11/`wgpu` Win, Metal macOS, Vulkan Linux), USB/BT HID scanner, file picker, label printing | Business logic or raw SQL |
| `magatzem-mobile` | `gpui-mobile` `staticlib`/`cdylib` entry points + Android (`CameraX`/ML Kit/NFC) & iOS (`AVFoundation`/CoreNFC) bridges | Business logic or raw SQL |

## 3. Local-First SQLite Discipline

- Configure every connection with:
  - `PRAGMA journal_mode = WAL;`
  - `PRAGMA foreign_keys = ON;`
  - `PRAGMA synchronous = NORMAL;`
  - `PRAGMA busy_timeout = 5000;`
- Wrap every local mutation in `BEGIN IMMEDIATE` so `sync_outbox`, `local_intents` (and `media_cache_queue` when attaching a photo) commit atomically.
- **Never mutate `*_view` tables from UI actions.** `*_view` belongs exclusively to the sync projector applying `snapshot`/`changes` from `magatzem-api`. Read queries fold `*_view` + active `local_intents`.
- When an outbox operation becomes `conflict` or `rejected`, set `local_intents.active = 0` so optimistic UI stops showing it as applied, while preserving the record for «Por revisar».
- Chain dependent outbox entries with `depends_on_json` (for example: photo upload + `/confirm` before `CreateItem` or `CreateIncident` referencing `photoMediaId`).

## 4. Non-Blocking Execution in GPUI

- **Never run SQLite queries, file I/O, image decoding/compression, or HTTP calls synchronously on GPUI's UI thread.**
- Offload storage, sync, and media tasks onto GPUI's background executor (`cx.background_executor().spawn(...)`) or dedicated worker channels, and update UI entities back on the foreground task (`cx.spawn(...)` + `cx.notify()`).
- Keep `-1/+1` and barcode/QR scan feedback instantaneous (<100 ms local intent + visual confirmation) so warehouse staff never fall back to paper or Excel.

## 5. `HardwareBridge` & Desktop/Mobile Ergonomics

- Interact with cameras, QR/barcode scanners, Bluetooth HID readers, NFC/RFID adapters, and label printers exclusively through `HardwareBridge` in `magatzem-ui`.
- **Desktop (`magatzem-desktop`):** treat USB/Bluetooth HID scanners as fast keyboard streams (prefix/suffix/Enter handling) without stealing focus unexpectedly during Cycle Count (`Tab`/`Enter` row navigation).
- **Mobile (`magatzem-mobile`):** use native *platform views* or native scanner overlays (`CameraX` + ML Kit on Android, `AVFoundation` on iOS) that stream decoded barcodes/QR or NFC tags back to Rust via async channels and trigger `cx.notify()`.
- **Offline media:** generate `mediaId` (`UUIDv7`) locally, compress image to WebP/JPEG into app cache, persist in `media_cache_queue`, and render from local cache immediately while `magatzem-sync` uploads to Garage when online.

## 6. Warehouse UI & Habit Invariants

- Optimize every screen for the **4 real moments**: 5 s quick `-1/+1`, 5 min keyboard/mobile cycle count, 1 min supplier restock + WhatsApp copy, 2 min receiving / blind receiving.
- **Adaptive forms:** show batch/expiry inputs only for `expirable_consumable`; show operational status/maintenance only for `reusable_asset`.
- **Cycle count integrity:** block positive deltas (`delta > 0`) on `expirable_consumable` inside quick count and prompt batch+expiry intake instead.
- **Legibility & silent sync:** never convey status by color alone (always text + icon); apply `tabular-nums` to all quantities, deltas, dates, and prices; keep normal background sync silent (show only actionable conflicts in «Por revisar»).

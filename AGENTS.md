# Magatzem — Agent Guide

Magatzem is a local-first warehouse & inventory desktop and mobile app (**Rust + GPUI + SQLite**) syncing with its separate backend repository **`magatzem-api`** (**Go `net/http` + PostgreSQL + Garage S3**). No monorepo.

## Code Navigation
- If a `.codegraph/` directory exists at the repo root, use `codegraph_explore` (MCP) or `codegraph explore "<query>"` before grep/reading files to trace symbols and crate call paths. Otherwise skip CodeGraph.

## Where to Read First
| Task | Read |
|---|---|
| Functional research, methodologies & RFID scope | [docs/investigacion-inicial.md](docs/investigacion-inicial.md) |
| System architecture, Cargo crates, Garage & sync | [docs/architecture.md](docs/architecture.md) |
| PostgreSQL authority & local SQLite schemas | [docs/database-schema.md](docs/database-schema.md) |
| HTTP REST `/v1`, Sync operations & RFID ingestion | [docs/api-v1.md](docs/api-v1.md) |
| Docs index & contract governance | [docs/README.md](docs/README.md) |
| Active plans & task rules | [tasks/README.md](tasks/README.md) |

## Skills (`.agents/skills/`)
- **Any UI/UX screen, GPUI component, or review:** [laws-of-ux](.agents/skills/laws-of-ux/SKILL.md)
- **Rust + GPUI + SQLite architecture & `HardwareBridge`:** [gpui-rust](.agents/skills/gpui-rust/SKILL.md)
- **Multi-file / multi-crate feature planning:** [planning-task-breakdown](.agents/skills/planning-task-breakdown/SKILL.md)
- **Implementation & bug fixes:** [minimal-code](.agents/skills/minimal-code/SKILL.md)
- **Framework/library API work (GPUI pre-1.0, `gpui-component`, `gpui-mobile`, SQLite crates):** [docs-first-framework-code](.agents/skills/docs-first-framework-code/SKILL.md)
- **Pre-merge / diff review:** [code-review](.agents/skills/code-review/SKILL.md)

## Workflow & Domain Invariants
- Read the relevant `docs/` specification before designing or changing features; keep `docs/` and vendored `contracts/api-v1/` aligned with code.
- Plan broad work in `tasks/P-YYYYMMDD-NN-slug/`; stop at checkpoints for user approval; never commit, push, or deploy without explicit user request.
- **Two-repo isolation (no monorepo):** `magatzem` owns client crates (`magatzem-core`, `magatzem-storage`, `magatzem-sync`, `magatzem-ui`, `magatzem-desktop`, `magatzem-mobile`) and never connects directly to PostgreSQL or holds Garage S3 keys. `magatzem-api` owns server authority, PostgreSQL migrations, Garage presigning, and `contracts/api-v1/`.
- **Local-first & silent sync:** keep accepted remote views (`*_view`) strictly separated from `sync_outbox`, `local_intents`, and `media_cache_queue`; run SQLite writes in `BEGIN IMMEDIATE` transactions (`WAL`, `foreign_keys = ON`); keep normal background sync silent in UI and surface only real conflicts (`INSUFFICIENT_STOCK`, `VERSION_CONFLICT`, revoked permissions) in «Por revisar».
- **Warehouse domain invariants:** Kardex (`inventory_movements`) is immutable *append-only*; never create silent negative stock; adapt forms dynamically to `item_kind` (`consumable`, `expirable_consumable`, `reusable_asset`); enforce automatic FEFO on fast outflows and block positive cycle-count deltas without batch/expiry on `expirable_consumable`; keep exceptions fast (<10 s incident/quarantine with photo); keep `rfid_tags` N:1 physical instance identity separate from SKU/barcode.
- **Habit-first UX & visual judgment:** complexity lives in the engine, never on the warehouse worker's screen; optimize the 4 real moments (5 s `-1/+1`, 5 min keyboard/mobile cycle count, 1 min supplier restock + WhatsApp, 2 min receiving / blind receiving); never rely on color alone for status (always text + icon); use `tabular-nums` on all quantities, deltas, dates, and monetary values.

## Verification
*(Active once the Cargo workspace is initialized)*
- Workspace tests: `cargo test --workspace --locked`
- Lints & static checks: `cargo clippy --workspace --all-targets`
- Windows MSVC builds/tests requiring native C/SQLite/Windows deps:
  `cmd /c 'call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked'`

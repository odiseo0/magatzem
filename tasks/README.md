# Plan and Task Names

Use one stable ID for each body of planned work.

## Plan ID

Format:

```text
P-YYYYMMDD-NN-short-slug
```

Example:

```text
P-20261218-01-cargo-sqlite-foundation
```

- `P` means plan.
- `YYYYMMDD` is the local creation date.
- `NN` is the next two-digit plan number for that date, starting at `01`.
- `short-slug` is two to five lowercase words that name the outcome.

Scan `tasks/` before assigning `NN`. Do not reuse or rename a plan ID after creation.

## Plan files

Each plan has its own folder:

```text
tasks/
└── P-20261218-01-cargo-sqlite-foundation/
    ├── plan.md
    └── todo.md
```

Keep completed and superseded plan folders. They are project history.

If the user selects an external tracker, keep `plan.md` in the plan folder and put tracker links in it. Do not create a duplicate `todo.md`.

## Task and checkpoint IDs

Use task IDs in order:

```text
T01
T02
T03
```

Use checkpoint IDs in order:

```text
C01
C02
```

Within a plan, short references such as `T02` are enough. Across plans, use the full reference:

```text
P-20261218-01-cargo-sqlite-foundation/T02
```

Do not renumber tasks or checkpoints after the user approves the plan. Append new IDs instead.

## Status values

Plan status:

```text
Draft
Approved
In progress
Blocked
Completed
Superseded
```

Task status:

```text
Todo
In progress
Blocked
Done
```

Only the user can move a plan from `Draft` to `Approved`. Keep at most one task `In progress` unless the approved plan calls for parallel work.

When a plan is superseded, keep it and link to the plan that replaces it.

Do not reopen or rewrite a completed or superseded plan. Create a new plan ID and link the related older plan.

## Architecture checks for each plan

Read [investigacion-inicial.md](../docs/investigacion-inicial.md), [architecture.md](../docs/architecture.md), [database-schema.md](../docs/database-schema.md), and [api-v1.md](../docs/api-v1.md). Closed plans record past work; they do not override the current architecture.

Each new plan must state:

- The Cargo crate owner (`magatzem-core`, `magatzem-storage`, `magatzem-sync`, `magatzem-ui`, `magatzem-desktop`, `magatzem-mobile`), local SQLite tables/intents/media queue, and public interfaces (`HardwareBridge` when hardware or native platform bridges are involved).
- Offline guarantees: what works without a network (including local photo caching for Garage), which data must already be local, and how saved changes survive a crash or restart (`WAL` + `BEGIN IMMEDIATE`).
- Sync and two-repo boundary: how pending operations (`qtyDelta`), optimistic versions (`expectedVersion`), permissions, media uploads, and RFID tags align with `contracts/api-v1/` owned by `magatzem-api`. The client must never have direct SQL access to PostgreSQL or Garage S3 credentials.
- Focused checks for offline operation, failed API or Garage requests, and conflict recovery («Por revisar»). State which remote or hardware checks are outside the plan.
- Which shared contracts, Cargo traits, and migrations must be fixed before independent tasks can run in parallel. Name the shared files and integration owner.

Keep one owner for each contract source across the two repositories (`magatzem-api` owns `contracts/api-v1/`, server authority, PostgreSQL migrations, and Garage presigning; `magatzem` owns local SQLite projections/outbox and native desktop/mobile UI). Keep backend implementation out of client plans.

Offline work uses the last valid permissions synced for the workspace. Permission changes and integration token issuance/revocation are online-only.

For a base that enables later work, give each task a reason, the crates or workflows it enables, and its prerequisites. Do not create empty modules only to match a directory tree.

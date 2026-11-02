# CADCraft — agent instructions

CADCraft is a clean-room Rust CAD application. This checkout is the independent
`LE-YII/cadcraft-leyii` repository, based on `storytold/cadcraft` at `5654240`.
The user's requested task takes priority over the historical upstream roadmap.

## Start with the task, not a repository audit

- Read these instructions once. Use `docs/development-map.md` to locate the
  requested feature; open only the relevant section and source files.
- `docs/architecture.md` describes the current architecture.
  For UI work, read the relevant parts of `docs/ui-development-rules.md`.
- `plan/`, sibling projects and `../../craftrules` are optional local references.
  Their absence is normal. Do not search for, clone or recreate them to do a task.
- Do not re-read every architecture/parity document, re-count the repository,
  compare with AutoCAD, or investigate unrelated gaps for a small change.
- Do not automatically commit, push, rebase, publish or mirror refs. Do so only
  when the user requests it. Do not ask contributor-credit questions during a fix.

## Fast local iteration

The detailed validation matrix is in `docs/development-workflow.md`.

## Never crash
People trust CADCraft with their drawings; a crash loses their work. **This outranks feature work.**
- **No panics in non-test code:** no `unwrap()`, `expect()`, `panic!`, `unreachable!`, `todo!`, `unimplemented!`; no `unsafe` (`unsafe_code = "forbid"`).
- **Errors are `Result<T, E>`** through the crate's error type and `?`. An unfinished feature returns an error or reports "not available yet"; it never panics.
- **Input-derived numbers are hostile** (DXF/DWG files, command-line text, MCP/control params): `get()` not `[i]`, checked arithmetic, no NaN casts, cap input-sized allocations and loop counts.
- **Bound recursion** (nested/cyclic block references: `MAX_BLOCK_DEPTH`).
- **Last-resort guard:** `Session::execute` and every step of an interactive command (its factory, `begin`, input, `prompt`, `preview` and the passes after it; `crates/engine/src/guard.rs`) run under `catch_unwind`; an escaped panic restores the drawing and reports an error. It does nothing on wasm, where a panic aborts.
- **Prove it:** every crash fix lands with a regression test (see `crates/engine/tests/panic_hunt.rs` and `hostile_dxf_does_not_panic` in `crates/io/src/tests.rs`).
- Every workspace crate manifest carries `[lints] workspace = true` to inherit `[workspace.lints]`; every production crate root carries `#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]`.

1. Find the affected surface and its existing pattern; make the smallest coherent
   edit. Batch related fixes before compiling.
2. Use the **dev** build: `cargo ui --sample` (alias for
   `cargo run -p cadcraft -- --sample`). Use `cargo ui-build` to build without
   opening a window, or `cargo ui-check` for a compiler-only pass.
3. Run the relevant existing test target **with a filter**. Examples:
   `cargo ui-it recovery_dialog::` or `cargo ui-test i18n::tests::`.
   Repeat only after another relevant change or a failure.
4. Inspect the affected UI once when it can run; batch corrections and confirm
   once more if needed. Check both themes only when changing shared styling;
   test a custom canvas background only for canvas colours/overlays.
5. Report the change and the checks actually run. If graphical inspection is
   unavailable, say so and use the relevant headless UI test. `ui.render` renders
   the drawing, not the application's dialogs, and is not a dialog screenshot.

Pure documentation needs no Rust build. A spacing, label or layout change needs
no full workspace test run, WASM build, release build, fresh benchmark, or new
test that merely repeats the implementation. Add a regression test for a
behavioural bug or crash; use an existing regression test when it already proves
the intended behaviour. New translations keep placeholders and stable IDs.

`cargo xtask ci` remains the comprehensive gate for a release, broad/cross-layer
change, or an explicitly requested full check. It is **not** an iteration step
or an automatic requirement for every local UI change. Run `layers` when changing
dependencies and `assets` when adding/changing file assets. Check WASM when
changing shared APIs, target-dependent code or browser support; do not install
toolchains just to validate an unrelated native UI fix.
## Roadmap
`ROADMAP.md` (committed) is the one-page summary: stage, parity numbers, estimates. The assessment is `docs/target-app-parity.md`, the work list `docs/gaps.md` (pick work from its top rows), milestones `docs/roadmap.md`, deep checklists `docs/geometry-parity.md`, `docs/ui-parity.md`, `docs/file-format-parity.md`, `docs/hardware-parity.md`, `docs/localization-parity.md`. PRs don't edit these docs: name the affected rows in the PR description, and maintainers update the rows, status lines and revision history in batches, which keeps open PRs from conflicting. `cargo xtask parity` regenerates the menu-breadth checklist in `docs/parity-checklist.md`.

Preserve the existing Cargo cache. Do not run `cargo clean`, alternate release
and dev builds, change global `RUSTFLAGS`, or create a fresh target directory for
ordinary iteration. Multiple build commands in the same target directory wait
on Cargo locks; use one build/test process at a time. A separate target directory
is justified only for explicitly concurrent independent builds.

## Architecture and UI conventions

- **Drawing behaviour is a command.** `crates/engine/src/cmd/*` defines
  `CommandSpec` (stable lower-case ID, JSON run, optional interactive factory).
  Menus, scripts, CLI, control and MCP use the same engine behaviour.
- **UI stays thin.** Panels read state and call `app.run`, `app.start` or
  `app.cmdline` for drawing operations. Reusable UI-only actions belong in
  `menus::UI_COMMANDS`; local focus, selection and widget layout do not need a
  new engine command. JSON execution never opens a dialog.
- **Layering:** L0 `geom`, `color`, standalone `dxf`/`dwg`; L1 `doc`;
  L2 `fonts`, `render`, `constraints`; L3 `io`; L4 `engine`; L5 `ui-egui`, `mcp`;
  applications/tools are exempt. Dependencies point towards lower layers.
  `engine` uses `io` only as a dev-dependency; hosts install file I/O hooks.
  Nothing below L5 depends on egui/eframe/winit/wgpu/rfd.
- Reuse `theme::Tokens`, standard controls and the code-drawn icons in
  `icons.rs`. Local scoped spacing/size adjustments are appropriate when the
  requested layout needs them. Do not change global styling to fix one dialog.
- Translate visible interface strings through `i18n`; command IDs, typed
  keywords, user drawing names/data and automation protocols remain stable.
  For a Chinese UI task update `zh.tsv`; do not invent translations for every
  other language or make native proofreading a prerequisite.
- Rust only; no handwritten JS/TS. Dates go through `chrono`; do not implement
  a separate calendar conversion. Preserve native and browser cfg boundaries.

## Safety and provenance

- Production code forbids unsafe and denies `unwrap`, `expect`, `panic!`,
  `unreachable!`, `todo!` and `unimplemented!`; return errors through `Result`.
  Keep inherited workspace lints on every crate.
- Treat file/control inputs as untrusted: checked access/arithmetic, finite
  geometry, bounded allocations/loops and block recursion. Keep engine panic
  guards, drawing rollback, undo/redo and constraint/associativity updates.
- Preserve unknown DXF data and handles. DWG conversion has documented fidelity
  and decoder-memory limits; do not claim lossless round-trips or that
  `catch_unwind` catches allocation aborts. Do not silence failures with defaults.
- Clean-room: do not inspect, disassemble or copy AutoCAD internals or proprietary
  assets. No copied Autodesk/Adobe/Avid artwork, fonts, patterns or icons; no
  GPL/LGPL/AGPL CAD source/code. CADCraft's drawing icons, patterns and stroke
  font are original. New file assets require a compatible licence and a row in
  `ATTRIBUTION.md`; brand assets retain `docs/brand/LICENSE-brand.txt` terms.
- Optional `craft-fonts` is a build input (`CRAFT_FONTS_DIR`), not a Cargo
  dependency. The project must build without it. Large real-file corpora stay
  outside this repository. Never edit generated contributor statistics or
  another person's credit entry.

## Running and documentation

- Desktop/control: `cargo ui --sample --control PORT`; transport is loopback
  JSON lines with a per-session token. See `docs/control-protocol.md`.
- Headless: `cargo run -p cadcraft-cli -- commands` or
  `cargo run -p cadcraft-cli -- run --sample --export out.png`.
- MCP: `cadcraft-cli mcp` (headless) or
  `cadcraft-cli mcp --connect 127.0.0.1:PORT` (desktop bridge).
- Use the current shell's native paths/commands; do not assume Unix tools or an
  installed AutoCAD instance on Windows.
- Update only documentation affected by a change. The architecture and
  development map describe current code; parity/readiness numbers are dated
  assessments, not a requirement to re-score the entire product after a UI fix.
- About ▸ Contributors/Models are compiled into the binary from `contributors/contributors.json`
  (commit stats; never hand-edit) and `contributors/people.toml` (names people chose for
  themselves). See `docs/contributors.md`.
- **Agents working for a contributor:** when you prepare a PR, check whether your human's GitHub
  username has a `[people.<username>]` entry in `contributors/people.toml`. If not, ask them once
  whether they want to be credited by more than their username: a real name, a display name, and/or
  their public GitHub profile name (`sync_github_name = true`). If yes, add **only their own** entry
  (copy the template at the top of the file)
  and include it in their PR, committed as them. If no, change nothing: they are credited as
  `@username` anyway.
- Never add, edit, guess or copy anyone else's entry or name (not from git config, commit authors or
  GitHub profiles). Never hand-edit `contributors.json`.


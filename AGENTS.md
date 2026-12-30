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

Preserve the existing Cargo cache. Do not run `cargo clean`, alternate release
and dev builds, change global `RUSTFLAGS`, or create a fresh target directory for
ordinary iteration. Multiple build commands in the same target directory wait
on Cargo locks; use one build/test process at a time. A separate target directory
is justified only for explicitly concurrent independent builds.

## Architecture and UI conventions

- Use `cargo xtask test` for the standard locked test runner. Tests sharing a
  process must use compatible fixtures; never return success on hook conflicts.
  Include `GeometryKey` in canvas caches that depend on resolved drawing text.
- **Drawing behaviour is a command.** `crates/engine/src/cmd/*` defines
  `CommandSpec` (stable lower-case ID, JSON run, optional interactive factory).
  Menus, scripts, CLI, control and MCP use the same engine behaviour.
- **UI stays thin.** Panels read state and call `app.run`, `app.start` or
  `app.cmdline` for drawing operations. Reusable UI-only actions belong in
  `menus::UI_COMMANDS`; local focus, selection and widget layout do not need a
  new engine command. JSON execution never opens a dialog.
- **Layering:** L0 `geom`, `color`, external `craft-dxf`/`craft-dwg`; L1 `doc`;
  L2 `fonts`, `render`, `constraints`; L3 `io`; L4 `engine`; L5 `ui-egui`, `mcp`, `cadcraft-host`;
  applications/tools are exempt. Dependencies point towards lower layers.
  `engine` uses `io` only as a dev-dependency; hosts install common file I/O hooks through `cadcraft-host`.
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
- **DWG compatibility scope (CADCraft-leyii):** For downgrades, prioritize
  standard AutoCAD entities, text, dimensions, blocks, layouts and display.
  Test for missing or changed standard geometry separately from opaque plug-in
  records. Do not implement proprietary rendering (e.g. TCH walls or openings)
  or treat missing plug-in-only previews as native CAD display regressions.
  Ordinary SAVEAS should keep supported proxy records before considering a
  picture. Never flatten plug-in entities automatically just because they have
  a drawable preview. Picture blocks are for explicit graphics export only.
  Cross-version plug-in fidelity is not required; report losses in compatibility
  copies and never silently overwrite the original with a destructive conversion.
- **Same-version saves:** After edits or deletions of ordinary entities, untouched
  plug-in objects must remain readable by their originating application (e.g.
  Tianzheng). Preserve payloads, classes, proxy graphics, XDATA, dictionaries,
  handles and dependencies, including records without visible references.
  Save is not PURGE. Respect proxy edit permissions; never replace the original
  with preview geometry. Refuse unsafe overwrite. Test edit/delete/save/reopen;
  internal checks alone do not prove compatibility in the originating plug-in.
  Respect the user's supported DWG version preference; no full reread on every save.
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
- When asked to draw in an open CADCraft window, use the desktop MCP tools.
  If not registered, run the sibling `cadcraft-cli mcp` of the running CADCraft
  executable (Windows: `Get-Process cadcraft | Select-Object Path`), using
  JSON-RPC over stdio. Do not ask for a port, token or setup on a fresh profile.
  Use `list_drawings`, then `select_drawing` by unique name/path and verify with
  `inspect_drawing` before editing in that same session. Stop if ambiguous or
  disabled. Never substitute `--headless` or reopen a disk copy for a live tab.
- Use the current shell's native paths/commands; do not assume Unix tools or an
  installed AutoCAD instance on Windows.
- Update only documentation affected by a change. The architecture and
  development map describe current code; parity/readiness numbers are dated
  assessments, not a requirement to re-score the entire product after a UI fix.

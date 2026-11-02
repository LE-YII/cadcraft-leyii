# Localization status and remaining gaps

> **Last reviewed:** 2026-10-10 · **Last updated:** 2026-10-30 · **Change:** minor (Bosnian added; previously minor: the command line enables the OS IME and handles composition/commit, so single-line TEXT edits accept CJK input; previously: Brazilian Portuguese row updated and terminology reviewed; previously: Swedish catalog completed with the 95 strings added since; previously: Swedish catalog added: complete catalog, menu headings, native-speaker terminology review; previously: complete current Korean catalog with Hangul font coverage) · **Target:** Autodesk AutoCAD 2027 for Mac (26.0)

## Current implementation

CADCraft has **English plus 15 translated TSV catalogs** (16 languages). Preferences support
Auto/system language, live switching and persistence. English source strings are lookup keys;
ordinary labels, context keys, placeholders and plural forms are validated by tests.

The UI translation layer is `crates/ui-egui/src/i18n.rs` and `i18n/*.tsv`.
Command labels/menu headings and marked UI literals are collected for the gap report.
The Simplified Chinese report is currently **`zh: nothing missing`** for that collected set.
It does not prove every dynamic/uncatalogued message is translated or that native proofreading
and every platform's visual review have been completed.

| Language | Runtime code | Catalog | TSV data rows |
|---|---|---|---:|
| English | en | source language | — |
| Arabic | ar | ar.tsv | 1238 |
| Czech | cs | cs.tsv | 1224 |
| German | de | de.tsv | 1040 |
| Greek | el | el.tsv | 1338 |
| Spanish | es | es.tsv | 1252 |
| French | fr | fr.tsv | 1013 |
| Hungarian | hu | hu.tsv | 1334 |
| Italian | it | it.tsv | 1360 |
| Korean | ko | ko.tsv | 1244 |
| Brazilian Portuguese | pt-BR | pt_br.tsv | 1252 |
| Russian | ru | ru.tsv | 1014 |
| Swedish | sv | sv.tsv | 1439 |
| Turkish | tr | tr.tsv | 1338 |
| Ukrainian | uk | uk.tsv | 1365 |
| Simplified Chinese | zh | zh.tsv | 1508 |

Counts include non-comment rows with three TSV fields, including context and plural entries;
they are not percentages and do not indicate linguistic quality. They are a dated snapshot,
not a requirement to recount the catalogs after every UI task.

## What remains

- Engine diagnostics, CLI/MCP replies and command history generally remain English.
  English fallbacks for uncollected/dynamic interface text may remain.
- CJK, Hangul and Arabic require suitable glyph coverage. System or optional craft-fonts
  fallbacks are distinct from whether a translation exists; unavailable font coverage can
  cause an English fallback with an explanation.
- Drawing text supports Arabic-script shaping/bidi and MTEXT formatting; the application UI
  itself is not fully mirrored for right-to-left use. Indic shaping and vertical-text depth
  are separate work.
- The command line enables IME for text prompts and handles composition/commit. This does
  not establish that every IME path works on every supported desktop/browser platform.
- Japanese, Hindi, Indonesian and Vietnamese do not currently have interface catalogs here.
- Native proofreading status is not newly established by this source review. Earlier
  contributor reviews and their provenance remain in the revision history and Git history.
- Command IDs, typed keywords, drawing contents and user names are not translated.
  Default layout labels may be localised for display while DXF layout names remain unchanged.

## Scoped verification

```powershell
cargo ui-test i18n::tests::
cargo ui-test i18n::tests::translation_gaps -- --ignored --exact --nocapture
```

The ordinary i18n suite tests catalog syntax, placeholders/plurals, locale selection,
live switching without drawing/automation mutation, dialog rendering and font-chain coverage.
The ignored gap report is informational. Missing translations are not automatically a build
failure and a clean collected-key report is not a full-product translation guarantee.

A Chinese UI change should update its affected Chinese keys and check the relevant surface.
Do not make a small label/spacing change depend on translating every other language.
See [development-workflow.md](development-workflow.md) for the full scope matrix.

## Historical assessment

The older 0% Chinese/Spanish rows and the claim that only German and Korean were available
did not describe this branch. The old twelve-language completion-hour estimate is withdrawn
as a current estimate. No new AutoCAD language-parity score is asserted here.
## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-10-30 | minor | Bosnian (`bs`, Latin, Ijekavian) added: 1,442 rows, one/few/other plurals, `bs-*` locales; AI-assisted, native proofreading pending |
| 2026-10-22 | minor | Command line IME: enabled while a prompt collects text, composition shown but not saved, commit inserted once; single-line TEXT edits accept CJK input (#1761) |
| 2026-10-19 | minor | Brazilian Portuguese: row brought up to date (it still read 0%); native-speaker terminology pass on 69 rows (Bind as Integrar, prompt keywords and SPDX kept in English, Thaw Layer, Snap type, Revolve fixed; snap, viewport, grip, offset, layer on/off and multiline wording made consistent with Brazilian usage) |
| 2026-10-15 | minor | Greek (`el`) catalog: 1,330 rows, context/plural/locale/font tests; review pending |
| 2026-10-14 | minor | Swedish completed: 95 rows for strings added since (Hatch and Gradient dialog, Block Editor, REFEDIT, multileader editing, Options selection settings, MTEXT editor, recent files); 1,330 rows, every key of the Ukrainian reference catalog |
| 2026-10-18 | minor | Turkish added: 1,330 rows (the existing catalog union), single count form, four menu headings, prompt keywords kept in English; locale/preferences/menu/live-switch/dialog/font tests; no gaps in the marked UI literals; AI-assisted, the running app reviewed by a native speaker |
| 2026-10-13 | minor | Hungarian added: 1,326 rows, a single count form, menu headings, locale/preferences/menu/font/render tests; no gaps in the marked UI literals; native proofreading pending |
| 2026-10-13 | minor | Swedish added: 1,235 rows, one/other plurals, menu headings, locale/preferences/menu/font/render tests; no gaps in the marked UI literals; terminology and the running app reviewed by a native speaker |
| 2026-10-13 | minor | Korean added: full 1,235-row existing catalog union, single count form, locale/persistence/live-switch tests, and validated Hangul UI fonts; native review and platform verification pending |
| 2026-10-12 | minor | Italian added: 1,227 rows, one/other plurals, two `menu` headings, locale/preference/plural/font tests; AI-assisted, native proofreading pending |
| 2026-10-12 | minor | Brazilian Portuguese catalog completed by @RicSchonfelder: 238 rows added (1,231 total), now covering the reference catalog and every marked UI literal, gaps 0; bundled-font glyph test for the catalog's accented letters |
| 2026-10-11 | minor | Czech added: 1,202 rows, one/few/other plurals, locale/preferences/menu/font/render tests; independent review pass; native proofreading pending |
| 2026-10-11 | minor | German catalog landed: `de` preference and catalog, per-language plural rules; non-English languages 1 → 2; total hours 60–100 → 55–95 |
| 2026-10-10 | minor | Right-to-left drawing text: bidi and Arabic-script shaping in TEXT and MTEXT (#287) |
| 2026-10-10 | minor | Ukrainian catalog landed on main (#36): catalog infrastructure exists, Ukrainian partial; total hours 70–110 → 60–100 |
| 2026-10-10 | major | First localization measurement against AutoCAD 2027 for Mac's bundle localizations |

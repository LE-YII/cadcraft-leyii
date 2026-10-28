# CADCraft roadmap

> Source snapshot reviewed: 2026-10-28, branch functionality at `07c6238f`,
> plus the local development-workflow fixes described below.
> Version: 0.13.0. Stage remains **pre-alpha**; no new readiness percentage is claimed.

This independent branch of CADCraft targets reliable 2D drafting first.
Current architecture is documented in [docs/architecture.md](docs/architecture.md);
task navigation is in [docs/development-map.md](docs/development-map.md).

## Current source status

| Area | Present in the current code | Remaining boundary |
|---|---|---|
| Drawing and editing | 444 engine commands, 264 interactive; lines, curves, modify operations, snaps/tracking, grips, layers | Command presence does not prove every option or numerical edge case |
| Annotation | Dimensions and associativity, text/MTEXT, leaders, tables, hatch patterns/gradients | Formatting and interoperability still need representative-file checks |
| Blocks and references | BEDIT/BSAVE/BCLOSE, REFEDIT, attributes, XREF attach/load/manage | Dynamic-block and xref editing/clipping depth remains incomplete |
| Layouts and plotting | Paper space, viewports, page setup, PDF plotting, plot styles | Real printer/plotter and cross-application fidelity remain separate checks |
| DXF | ASCII/binary; selectable write versions 2000–2018; preservation of unknown/foreign data | Preservation has editing/reference-remapping limits |
| DWG | Native acadrust bridge, read/write; selectable 2000–2018 output | Unmodelled data can still be lost; third-party decoder memory limits remain |
| Constraints and automation | Parametric solver, AutoLISP subset, CLI, MCP, authenticated control channel | Full AutoLISP/plugin ecosystem compatibility is not claimed |
| [Languages](docs/localization-parity.md) | English + 15 TSV catalogs; live switching; Chinese collected-key gap report is clear | Engine diagnostics, automation replies, unmarked/dynamic text and native proofreading |
| Platforms | Desktop and WASM hosts share CadApp | No DWG on the web; current local toolchain has no WASM target installed |
| 3D | Some 3D entity types and geometry primitives | No complete solid/surface modelling kernel |

## This branch's recent work

- Independent development from upstream `5654240`, rather than a documentation-only copy.
- Simplified Chinese interface coverage and display-only localisation of default layout names.
- A way to restore the hidden menu bar from the drawing-tab strip.
- Recovery dialog button alignment, selection and double-click opening.
- GitHub Actions workflows removed deliberately in `8ccac5dc`; they are not silently reinstated.
- Architecture/navigation/agent instructions updated for the actual source.
- Dev builds and scoped checks are the normal UI iteration path; full release/CI checks remain
  available for broad changes or release work.
- Relocated-checkout paths corrected in local Git configuration, xtask and contributor build data.

## Development priorities

The user's active request selects the next task; old upstream issue rankings do not override it.

1. Keep local UI iteration short: focused edits, one dev build/test path, bounded visual review.
2. Preserve drawing data, undo/redo, constraints and panic/input guards while improving interaction.
3. For file-format work, use representative files and round-trip tests before claiming fidelity.
4. Expand command depth and compatibility according to an explicitly chosen workflow.
5. Treat 3D, platform packaging and ecosystem parity as separate substantial work.

See [development-workflow.md](docs/development-workflow.md) for the validation matrix.
`cargo xtask ci` remains available; it is not mandatory after each label or spacing edit.

## Historical assessments

The roughly 38% readiness, 50% menu breadth and agent-hour estimates previously shown here
were assessed on 2026-10-10 and were not re-measured when later features landed.
They are **historical estimates, not current measurements or delivery promises**.
The underlying assessment remains in [target-app-parity.md](docs/target-app-parity.md),
and the historical gates/milestones in [docs/roadmap.md](docs/roadmap.md).
Some gap rows have later progress notes; verify the relevant implementation before picking work.

For fresh structural counts, run `cargo xtask stats` and `cadcraft-cli commands` when needed.
A new readiness score requires a separate behavioural audit; it cannot be inferred from counts.

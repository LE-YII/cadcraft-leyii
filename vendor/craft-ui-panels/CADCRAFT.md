# CADCraft patch for craft-ui-panels

Source: `storytold/craft-libs` at `85856141f16244b6487273426b6b72973bc1225c`, `crates/ui-panels/src`.
The standalone manifest pins the same dependencies as the upstream workspace. Licenses are included.

In `src/docking/commands/dock.rs`, `DockCommandNames::Panel` also resolves `Dock Panel` through
`DockCommandWords`. This keeps the original command state, bindings and native window menu, without
a second state publication during layout. Remove the patch once upstream localizes this row.

//! CADCraft's parametric building plan.
//!
//! A raster floor plan carries pixels, not walls. This crate is the semantic layer a plan is
//! read into — axes, walls with openings, spaces with names — and the solver that turns those
//! parameters back into ordinary drawing entities. Moving a wall or resizing a door regenerates
//! the drawing, and a wall's faces stop where an opening is, so nothing needs trimming.
//!
//! ```text
//! image ──import──▶ Plan ──build──▶ LINE / ARC / LWPOLYLINE / TEXT
//!                    ▲  │
//!              edit ─┘  └─▶ annotated PNG for an agent
//! ```
//!
//! * [`model`] — the plan and its objects, `.cfplan` documents.
//! * [`build`] — walls, openings, axes and spaces as drawing entities.
//! * [`edit`] — the object-level command language (`W1 offset +120`).
//! * [`import`] — a raster underlay read into a first draft.
//! * [`spaces`] — closed areas found and named.
//! * [`view`] — the gridded, numbered screenshot an agent reasons over.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod build;
pub mod edit;
pub mod import;
pub mod model;
pub mod network;
pub mod spaces;
pub mod view;

pub use build::{BuildOptions, Generated, LAYERS, build};
pub use edit::{EditOutcome, apply as apply_edits, edit_help};
pub use import::{ImportFailure, ImportOptions, ImportReport, import, import_detailed};
pub use model::{Axis, Justify, Label, Opening, OpeningKind, Plan, PlanError, SCHEMA, Side, Space, Wall};
pub use network::extend as extend_walls;
pub use spaces::{SpaceOptions, detect as detect_spaces};

/// The longest edit script accepted (8 KiB): far more than a plan's worth of commands for one
/// call, and bounded so a hostile client can't make the parser spin.
pub const MAX_EDIT_BYTES: usize = 8 << 10;

/// The most entities one build may produce, so a degenerate plan can't exhaust memory.
pub const MAX_GENERATED: usize = 200_000;

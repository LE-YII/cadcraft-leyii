//! Keep real GPU draws in one process (one software device at a time), separate
//! from OPEN tests. Opening another drawing changes the process-wide SHX search
//! path, which legitimately invalidates GeometryKey between mesh-reuse frames.

#[path = "it/gpu_origin_stability.rs"]
mod gpu_origin_stability;
#[path = "it/gpu_viewport_stencil.rs"]
mod gpu_viewport_stencil;
#[path = "it/software_gpu.rs"]
mod software_gpu;

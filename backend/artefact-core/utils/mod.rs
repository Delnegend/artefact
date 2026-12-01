#![allow(clippy::too_many_arguments, clippy::similar_names)]

/// Cache-line-aligned floating-point storage.
pub mod aligned;
/// Solver working buffers and initialization.
pub mod auxiliary;
/// Conversion between raster and block order.
pub mod blocks;
/// Eight-by-eight discrete cosine transforms.
pub mod dct;
/// Shared arithmetic macros.
pub mod macros;

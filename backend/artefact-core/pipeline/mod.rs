/// Scalar reference solver.
pub mod scalar;
/// SIMD-accelerated CPU solver.
pub mod simd;

/// GPU-accelerated solver and device context.
#[cfg(feature = "gpu")]
pub mod gpu;

/// Cross-pipeline equivalence tests.
#[cfg(test)]
mod tests;

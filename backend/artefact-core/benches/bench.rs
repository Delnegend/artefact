//! Criterion benchmarks for CPU solver kernels and full solves.
#![feature(portable_simd)]
#![allow(dead_code)]

/// Raster-to-block conversion benchmarks.
mod blocks;
/// Sample conversion benchmarks.
mod casting;
/// Discrete cosine transform benchmarks.
mod dct;
/// SIMD initialization benchmarks.
mod init_slice;
/// Full CPU solve benchmarks.
mod solve;
/// Total-variation kernel benchmarks.
mod tv;
/// Parallel total-variation benchmark implementation.
mod tv_par;
/// Wide SIMD total-variation benchmark implementation.
mod tv_simd64;

use criterion::{criterion_group, criterion_main};

criterion_group!(
    benches,
    blocks::blocks_benches,
    init_slice::init_slice_benches,
    casting::casting_benches,
    dct::dct_benches,
    tv::tv_benches,
    solve::solve_benches,
);
criterion_main!(benches);

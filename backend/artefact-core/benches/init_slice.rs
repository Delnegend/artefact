use std::simd::f32x8;

use criterion::Criterion;
use rand::RngExt;

/// Initialize seven lanes using a slice copy and zero the last lane.
fn init_with_copy(target: [f32; 64]) -> f32x8 {
    f32x8::from_array({
        let mut tmp = [0.0; 8];
        tmp[0..=6].copy_from_slice(&target[0..=6]);
        tmp
    })
}

/// Initialize seven lanes individually and zero the last lane.
const fn manual_init(target: [f32; 64]) -> f32x8 {
    f32x8::from_array([
        target[0], target[1], target[2], target[3], target[4], target[5], target[6], 0.0,
    ])
}

/// Register SIMD initialization benchmarks.
pub fn init_slice_benches(c: &mut Criterion) {
    let mut target = [0.0; 64];
    let mut rng = rand::rng();

    for target_item in &mut target {
        *target_item = rng.random();
    }

    let mut group = c.benchmark_group("init_slice");

    group.bench_function("init_with_copy", |b| b.iter(|| init_with_copy(target)));
    group.bench_function("manual_init", |b| b.iter(|| manual_init(target)));
}

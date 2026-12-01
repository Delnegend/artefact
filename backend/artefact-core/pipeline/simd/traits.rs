use std::{
    ops::{Add, Div, RangeInclusive},
    simd::{Simd, cmp::SimdPartialEq},
};

/// Operations for writing SIMD lanes into slices.
pub trait WriteTo {
    /// Write every lane to a matching-length slice.
    fn write_to(&self, target: &mut [f32]);
    /// Write the inclusive lane range to a matching-length slice.
    fn write_partial_to(&self, target: &mut [f32], range: RangeInclusive<usize>);
}

/// Construct SIMD values from a slice placed at a lane range.
pub trait FromSlice {
    /// Load the slice into the inclusive lane range, leaving other lanes zero.
    fn from_range_slice(slc: &[f32], range: RangeInclusive<usize>) -> Self;
}

/// Element-wise division with zero for zero divisors.
pub trait SafeDiv {
    /// Perform element-wise division, but if the divisor is 0, the result is 0
    #[must_use]
    fn safe_div(&self, divisor: Self) -> Self;
}

/// Add slice values to SIMD lanes.
pub trait AddSlice {
    #[must_use]
    /// Add a full-width slice lane by lane.
    fn add_slice(&self, slice: &[f32]) -> Self;
    #[must_use]
    /// Add a short slice, treating missing lanes as zero.
    fn add_short_slice(&self, slice: &[f32]) -> Self;
    #[must_use]
    /// Add a slice into the inclusive lane range.
    fn add_range_slice(&self, slice: &[f32], range: RangeInclusive<usize>) -> Self;
}

// Blanket impls for every SIMD lane count, so the TV/TV2 kernels can be generic
// over `N` instead of macro-generated per width.
impl<const N: usize> WriteTo for Simd<f32, N> {
    fn write_to(&self, target: &mut [f32]) {
        target.copy_from_slice(self.as_array());
    }

    fn write_partial_to(&self, target: &mut [f32], range: RangeInclusive<usize>) {
        if let Some(src) = self.as_array().get(range) {
            target.copy_from_slice(src);
        }
    }
}

impl<const N: usize> FromSlice for Simd<f32, N> {
    fn from_range_slice(slice: &[f32], range: RangeInclusive<usize>) -> Self {
        let mut tmp = Self::splat(0.0);
        if let Some(dst) = tmp.as_mut_array().get_mut(range) {
            dst.copy_from_slice(slice);
        }
        tmp
    }
}

impl<const N: usize> SafeDiv for Simd<f32, N> {
    fn safe_div(&self, divisor: Self) -> Self {
        let mask = divisor.simd_ne(Self::splat(0.0));
        let mut tmp = [0.0; N];
        self.div(divisor).store_select(&mut tmp, mask);
        Self::from_slice(&tmp)
    }
}

impl<const N: usize> AddSlice for Simd<f32, N> {
    fn add_slice(&self, slice: &[f32]) -> Self {
        self.add(Self::from_slice(slice))
    }

    fn add_short_slice(&self, slice: &[f32]) -> Self {
        self.add(Self::load_or_default(slice))
    }

    fn add_range_slice(&self, slice: &[f32], range: RangeInclusive<usize>) -> Self {
        self.add(Self::from_range_slice(slice, range))
    }
}

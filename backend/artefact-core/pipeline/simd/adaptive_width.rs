/// A horizontal run of pixels processed together by the width-generic Total
/// Variation (TV) kernels.
#[derive(Debug, Clone, Copy)]
pub enum AdaptiveWidth {
    /// Eight lanes beginning at the stored horizontal coordinate.
    X8(u32),
    /// Sixteen lanes beginning at the stored horizontal coordinate.
    X16(u32),
    /// Thirty-two lanes beginning at the stored horizontal coordinate.
    X32(u32),
    /// Sixty-four lanes beginning at the stored horizontal coordinate.
    X64(u32),
}

/// Calls `$f::<N>(...$arg, run_start, $last)` with the lane width matching `$width`.
///
/// Keeps the direct, monomorphized calls (a `fn`-pointer dispatch loses them)
/// while letting callers pass their argument list only once.
macro_rules! dispatch_run {
    ($width:expr, $f:ident $(, $arg:expr)*; $last:expr) => {
        match $width {
            $crate::pipeline::simd::adaptive_width::AdaptiveWidth::X8(x) => {
                $f::<8>($($arg,)* x, $last)
            }
            $crate::pipeline::simd::adaptive_width::AdaptiveWidth::X16(x) => {
                $f::<16>($($arg,)* x, $last)
            }
            $crate::pipeline::simd::adaptive_width::AdaptiveWidth::X32(x) => {
                $f::<32>($($arg,)* x, $last)
            }
            $crate::pipeline::simd::adaptive_width::AdaptiveWidth::X64(x) => {
                $f::<64>($($arg,)* x, $last)
            }
        }
    };
}
pub(crate) use dispatch_run;

/// Greedy 64 > 32 > 16 > 8 tiling of a row, largest-first.
///
/// Assumes `max_rounded_px_w` is a multiple of 8 (JPEG guarantees this).
#[must_use]
pub fn adaptive_runs(max_rounded_px_w: u32) -> Vec<AdaptiveWidth> {
    let mut out = Vec::new();
    let mut idx = 0;
    while idx < max_rounded_px_w {
        let remaining = max_rounded_px_w.saturating_sub(idx);
        let (width, item) = if remaining >= 64 {
            (64, AdaptiveWidth::X64(idx))
        } else if remaining >= 32 {
            (32, AdaptiveWidth::X32(idx))
        } else if remaining >= 16 {
            (16, AdaptiveWidth::X16(idx))
        } else {
            (8, AdaptiveWidth::X8(idx))
        };
        out.push(item);
        idx = idx.saturating_add(width);
    }
    out
}

/// All-8-wide tiling, used by benches/tests as the fixed-width counterpart to
/// [`adaptive_runs`].
pub fn uniform_runs(max_rounded_px_w: u32) -> Vec<AdaptiveWidth> {
    (0..max_rounded_px_w)
        .step_by(8)
        .map(AdaptiveWidth::X8)
        .collect()
}

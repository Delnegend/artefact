use crate::utils::aligned::AlignedF32;

/// Horizontal and vertical forward differences for a component.
#[derive(Debug)]
pub struct PixelDifference {
    /// Horizontal pixel differences.
    pub x: AlignedF32,
    /// Vertical pixel differences.
    pub y: AlignedF32,
}

/// Working buffers for each component
#[derive(Debug)]
pub struct Aux {
    /// Discrete Cosine Transform (DCT) coefficients for `dct_gradient`
    pub cos: AlignedF32,

    /// Gradient (derivative) of the objective function
    pub obj_gradient: AlignedF32,

    /// Intermediate horizontal and vertical pixel differences.
    pub pixel_diff: PixelDifference,

    /// Image data
    pub fdata: AlignedF32,

    /// Previous step image data for FISTA
    pub fista: AlignedF32,
}

/// Component data needed to initialize solver working buffers.
pub trait AuxTraits {
    /// Number of elements [`AuxTraits::init_dct_target_into`] writes (the component's rounded
    /// pixel count, i.e. `block_count * 64`).
    fn cos_count(&self) -> usize;

    /// Upsample this component's `image_data` into `out` (length
    /// `max_rounded_px_count`).
    fn init_pixels_into(&self, max_rounded_px_w: u32, max_rounded_px_h: u32, out: &mut [f32]);

    /// Write the dequantized DCT coefficients into `out` (length
    /// [`AuxTraits::cos_count`]).
    fn init_dct_target_into(&self, out: &mut [f32]);
}

/// Nearest-neighbour upsample of a subsampled raster (`image_data`) to the full
/// rounded resolution, replicating each sample by the component's sampling factors.
pub fn upsample_pixels(
    image_data: &[f32],
    rounded_px_w: u32,
    rounded_px_h: u32,
    horiz_factor: usize,
    vert_factor: usize,
    max_rounded_px_w: u32,
    max_rounded_px_h: u32,
    out: &mut [f32],
) {
    let max_w = usize::try_from(max_rounded_px_w).unwrap_or(usize::MAX);
    let max_h = usize::try_from(max_rounded_px_h).unwrap_or(usize::MAX);
    let src_w = usize::try_from(rounded_px_w).unwrap_or(usize::MAX);
    let src_h = usize::try_from(rounded_px_h).unwrap_or(usize::MAX);
    if src_w == 0 || src_h == 0 || max_w == 0 || max_h == 0 || horiz_factor == 0 || vert_factor == 0
    {
        return;
    }
    let max_cy = src_h.saturating_sub(1);
    let max_cx = src_w.saturating_sub(1);

    for (y, dst_row) in out.chunks_exact_mut(max_w).take(max_h).enumerate() {
        let cy = y.checked_div(vert_factor).unwrap_or(0).min(max_cy);
        let Some(src_row_start) = cy.checked_mul(src_w) else {
            continue;
        };
        let Some(src_row) = image_data.get(src_row_start..src_row_start.saturating_add(src_w))
        else {
            continue;
        };
        for (x, dst) in dst_row.iter_mut().enumerate() {
            let cx = x.checked_div(horiz_factor).unwrap_or(0).min(max_cx);
            if let Some(&src) = src_row.get(cx) {
                *dst = src;
            }
        }
    }
}

impl Aux {
    /// Init a new auxiliary buffer
    ///
    /// # Arguments
    ///
    /// * `max_rounded_px_w` - Maximum rounded pixel width of the image
    /// * `max_rounded_px_h` - Maximum rounded pixel height of the image
    /// * `max_rounded_px_count` - 2 above values multiplied
    /// * `coef` - The coefficient data
    pub fn init(
        max_rounded_px_w: u32,
        max_rounded_px_h: u32,
        max_rounded_px_count: usize,
        coef: &impl AuxTraits,
    ) -> Self {
        let mut fdata = AlignedF32::zeros(max_rounded_px_count);
        coef.init_pixels_into(max_rounded_px_w, max_rounded_px_h, &mut fdata);

        let mut cos = AlignedF32::zeros(coef.cos_count());
        coef.init_dct_target_into(&mut cos);

        Self {
            cos,
            obj_gradient: AlignedF32::zeros(max_rounded_px_count),

            pixel_diff: PixelDifference {
                x: AlignedF32::zeros(max_rounded_px_count),
                y: AlignedF32::zeros(max_rounded_px_count),
            },

            fista: fdata.clone(),
            fdata,
        }
    }
}

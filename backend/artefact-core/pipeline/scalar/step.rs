use super::{
    coef::ScalarCoef, dct_gradient::dct_gradient, projection::project_onto_box, tgv::tgv_gradient,
    tv::tv_gradient,
};
use crate::utils::{aligned::AlignedF32, auxiliary::Aux, macros::mul_add};

/// One projected subgradient step (scalar reference): the Discrete Cosine
/// Transform (DCT) data-fidelity gradient plus the Total Variation (TV) and
/// Total Generalized Variation (TGV) gradients, a normalized descent step, and
/// the projection onto the quantized DCT box.
pub struct StepParams {
    /// Width of the full-resolution padded image.
    pub max_rounded_px_w: u32,
    /// Height of the full-resolution padded image.
    pub max_rounded_px_h: u32,
    /// Number of padded full-resolution pixels.
    pub max_rounded_px_count: usize,
    /// Number of active image channels.
    pub nchannel: usize,
    /// Length of the normalized descent step.
    pub step_size: f32,
    /// Second-order regularization weight.
    pub weight: f32,
}

/// Apply a scalar projected subgradient step to all channels.
pub fn solver_step(
    params: &StepParams,
    coefs: &[ScalarCoef],
    auxs: &mut [Aux],
    pweight: &[f32; 3],
) {
    let max_rounded_px_w = params.max_rounded_px_w;
    let max_rounded_px_h = params.max_rounded_px_h;
    let max_rounded_px_count = params.max_rounded_px_count;
    let nchannel = params.nchannel;
    let step_size = params.step_size;
    let weight = params.weight;

    for ((aux, coef), &pw) in auxs
        .iter_mut()
        .zip(coefs.iter())
        .zip(pweight.iter())
        .take(nchannel)
    {
        aux.obj_gradient = AlignedF32::zeros(max_rounded_px_count);

        // DCT coefficient distance
        if pw != 0.0 {
            dct_gradient(
                max_rounded_px_w,
                max_rounded_px_h,
                pw * 2.0 * 255.0 * 2.0_f32.sqrt(),
                coef,
                &aux.cos,
                &mut aux.obj_gradient,
            );
        }
    }

    // TV computation
    tv_gradient(max_rounded_px_w, max_rounded_px_h, nchannel, auxs);

    // TGV second order
    tgv_gradient(
        max_rounded_px_w,
        max_rounded_px_h,
        nchannel,
        auxs,
        weight / 2.0_f32.sqrt(),
    );

    // Performs a gradient descent step in the direction of the objective gradient
    // with a specified step size. The gradient is normalized before applying the step.
    for aux in auxs.iter_mut() {
        // Calculate Euclidean norm of the objective gradient
        let norm = aux
            .obj_gradient
            .iter()
            .fold(0.0, |acc, &x| mul_add!(x, x, acc))
            .sqrt();

        // Only update if gradient norm is non-zero
        if norm != 0.0 {
            for (fdata, &grad) in aux
                .fdata
                .iter_mut()
                .zip(aux.obj_gradient.iter())
                .take(max_rounded_px_count)
            {
                *fdata = step_size.mul_add(-(grad / norm), *fdata);
            }
        }
    }

    // Project onto DCT basis
    for (aux, coef) in auxs.iter_mut().zip(coefs.iter()) {
        project_onto_box(max_rounded_px_w, max_rounded_px_h, aux, coef);
    }
}

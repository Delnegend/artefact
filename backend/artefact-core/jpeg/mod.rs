/// Decode JPEG coefficients using zune-jpeg.
mod zune;

use zune_jpeg::sample_factor::SampleFactor;

/// Geometry, transform coefficients, and quantization for one JPEG component.
#[derive(Debug, Clone)]
pub struct Coefficient {
    /// Rounded up until the next multiple of 8
    pub rounded_px_w: u32,
    /// Rounded up until the next multiple of 8
    pub rounded_px_h: u32,
    /// Number of pixels in the padded component raster.
    pub rounded_px_count: u32,

    /// Result after dividing the pixel width by 8 and rounding up
    pub block_w: u32,
    /// Result after dividing the pixel height by 8 and rounding up
    pub block_h: u32,
    /// Number of 8-by-8 blocks in the component.
    pub block_count: u32,

    /// Horizontal component sampling factor.
    pub horizontal_samp_factor: SampleFactor,
    /// Vertical component sampling factor.
    pub vertical_samp_factor: SampleFactor,

    /// Quantized DCT coefficients in block order.
    pub dct_coefs: Vec<f32>,
    /// Quantization values for the 64 DCT frequencies.
    pub quant_table: [f32; 64],
}

/// Decoded JPEG dimensions and component coefficients.
#[derive(Debug)]
pub struct Jpeg {
    /// Number of image components.
    pub nchannel: u32,
    /// Original image width in pixels.
    pub real_px_w: u32,
    /// Original image height in pixels.
    pub real_px_h: u32,

    /// Coefficients for each component.
    pub coefs: Vec<Coefficient>,
}

/// JPEG data supplied as a file path or an in-memory buffer.
#[derive(Debug, Clone)]
pub enum JpegSource {
    /// Read JPEG bytes from this path.
    File(String),
    /// Decode these JPEG bytes directly.
    Buffer(Vec<u8>),
}

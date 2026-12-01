/*
 * Copyright (c) 2023.
 *
 * This software is free software;
 *
 * You can redistribute it or modify it under terms of the MIT, Apache License or Zlib license
 */

//! This module exports a single struct to store information about
//! JPEG image components
//!
//! The data is extracted from a SOF header.

use zune_core::log::trace;

use crate::{decoder::MAX_COMPONENTS, errors::DecodeErrors, sample_factor::SampleFactor};

/// Represents an up-sampler function, this function will be called to upsample
/// a down-sampled image
pub type UpSampler = fn(
    input: &[i16],
    in_near: &[i16],
    in_far: &[i16],
    scratch_space: &mut [i16],
    output: &mut [i16],
);

/// Component Data from start of frame
#[derive(Clone)]
pub struct Components {
    /// The type of component that has the metadata below, can be Y,Cb or Cr
    pub component_id: ComponentID,
    /// Sub-sampling ratio of this component in the x-plane
    pub vertical_samp: SampleFactor,
    /// Sub-sampling ratio of this component in the y-plane
    pub horizontal_samp: SampleFactor,
    /// DC huffman table position
    pub dc_huff_table: usize,
    /// AC huffman table position for this element.
    pub ac_huff_table: usize,
    /// Quantization table number
    pub quant_table_number: u8,
    /// Specifies quantization table to use with this component
    pub quant_table: [i32; 64],
    /// dc prediction for the component
    pub dc_pred: i32,
    /// How pixels do we need to go to get to the next line?
    pub width_stride: usize,
    /// Component ID for progressive
    pub id: u8,
    /// Whether we need to decode this image component.
    pub needed: bool,
    /// Upsample scanline
    pub raw_coeff: Vec<i16>,
    /// Decoded DCT coefficients for the component's blocks.
    pub dct_coefs: Vec<i16>,
    /// Upsample destination, stores a scanline worth of sub sampled data
    pub upsample_dest: Vec<i16>,
    /// previous row, used to handle MCU boundaries
    pub row_up: Vec<i16>,
    /// current row, used to handle MCU boundaries again
    pub row: Vec<i16>,
    /// Scratch destination for upsampling the first row.
    pub first_row_upsample_dest: Vec<i16>,
    /// Current position in the inverse DCT output.
    pub idct_pos: usize,
    /// Component width used when arranging MCU blocks.
    pub w2: usize,

    /// Horizontal and vertical upsampling required for this component.
    pub sample_ratio: SampleRatios,
    /// Multiplier used to size the upsampling buffer for particular sampling layouts.
    pub fix_an_annoying_bug: usize,

    /// Horizontal sampling factor relative to the image's maximum factor.
    pub horizontal_samp_factor: SampleFactor,
    /// Vertical sampling factor relative to the image's maximum factor.
    pub vertical_samp_factor: SampleFactor,
    /// Component width rounded to the MCU boundary, in pixels.
    pub rounded_px_w: u32,
    /// Component height rounded to the MCU boundary, in pixels.
    pub rounded_px_h: u32,
    /// Number of pixels in the rounded component plane.
    pub rounded_px_count: usize,
}

impl Components {
    /// Create a new instance from three bytes from the start of frame
    #[inline]
    pub fn from(a: [u8; 3], pos: u8) -> Result<Self, DecodeErrors> {
        // it's a unique identifier.
        // doesn't have to be ascending
        // see tests/inputs/huge_sof_number
        //
        // For such cases, use the position of the component
        // to determine width

        let id = match pos {
            0 => ComponentID::Y,
            1 => ComponentID::Cb,
            2 => ComponentID::Cr,
            3 => ComponentID::Q,
            _ => {
                return Err(DecodeErrors::Format(format!(
                    "Unknown component id found,{pos}, expected value between 1 and 4"
                )));
            }
        };

        let horizontal_samp = SampleFactor::try_from(a[1] >> 4).map_err(|x| {
            DecodeErrors::Format(format!(
                "Unknown horizontal sample found: {x}, expected 1, 2 or 4"
            ))
        })?;
        let vertical_samp = SampleFactor::try_from(a[1] & 0x0f).map_err(|x| {
            DecodeErrors::Format(format!(
                "Unknown vertical sample found: {x}, expected 1, 2 or 4"
            ))
        })?;
        let quant_table_number = a[2];
        // confirm quantization number is between 0 and MAX_COMPONENTS
        if usize::from(quant_table_number) >= MAX_COMPONENTS {
            return Err(DecodeErrors::Format(format!(
                "Too large quantization number :{quant_table_number}, expected value between 0 and {MAX_COMPONENTS}"
            )));
        }

        trace!(
            "Component ID:{id:?} \tHS:{horizontal_samp} VS:{vertical_samp} QT:{quant_table_number}"
        );

        Ok(Self {
            component_id: id,
            vertical_samp,
            horizontal_samp,
            quant_table_number,
            first_row_upsample_dest: vec![],
            // These two will be set with sof marker
            dc_huff_table: 0,
            ac_huff_table: 0,
            quant_table: [0; 64],
            dc_pred: 0,
            // set later
            width_stride: horizontal_samp.usize(),
            id: a[0],
            needed: true,
            raw_coeff: vec![],
            dct_coefs: vec![],
            upsample_dest: vec![],
            row_up: vec![],
            row: vec![],
            idct_pos: 0,
            w2: 0,
            sample_ratio: SampleRatios::None,
            fix_an_annoying_bug: 1,
            horizontal_samp_factor: SampleFactor::One,
            vertical_samp_factor: SampleFactor::One,
            rounded_px_w: 0,
            rounded_px_h: 0,
            rounded_px_count: 0,
        })
    }
    /// Setup space for upsampling
    ///
    /// During upsample, we need a reference of the last row so that upsampling can
    /// proceed correctly,
    /// so we store the last line of every scanline and use it for the next upsampling procedure
    /// to store this, but since we don't need it for 1v1 upsampling,
    /// we only call this for routines that need upsampling
    ///
    /// # Requirements
    ///  - width stride of this element is set for the component.
    pub fn setup_upsample_scanline(&mut self) {
        let row_len = self.width_stride.saturating_mul(self.vertical_samp.usize());
        let sampled_len = self.width_stride.saturating_mul(self.sample_ratio.sample());
        self.row = vec![0; row_len];
        self.row_up = vec![0; row_len];
        self.first_row_upsample_dest =
            vec![128; row_len.saturating_mul(self.sample_ratio.sample())];
        self.upsample_dest = vec![
            0;
            sampled_len
                .saturating_mul(self.fix_an_annoying_bug)
                .saturating_mul(8)
        ];
    }
}

/// Component ID's
#[derive(Copy, Debug, Clone, PartialEq, Eq)]
pub enum ComponentID {
    /// Luminance channel
    Y,
    /// Blue chrominance
    Cb,
    /// Red chrominance
    Cr,
    /// Q or fourth component
    Q,
}

/// Axes along which a component requires upsampling.
#[derive(Copy, Debug, Clone, PartialEq, Eq)]
pub enum SampleRatios {
    /// Upsample horizontally and vertically.
    HV,
    /// Upsample vertically only.
    V,
    /// Upsample horizontally only.
    H,
    /// No upsampling is required.
    None,
}

impl SampleRatios {
    /// Return the corresponding total sample expansion factor.
    #[must_use]
    pub const fn sample(self) -> usize {
        match self {
            Self::HV => 4,
            Self::V | Self::H => 2,
            Self::None => 1,
        }
    }
}

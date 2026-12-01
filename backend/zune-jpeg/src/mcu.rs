/*
 * Copyright (c) 2023.
 *
 * This software is free software;
 *
 * You can redistribute it or modify it under terms of the MIT, Apache License or Zlib license
 */

//! Baseline minimum coded unit decoding and restart handling.

use alloc::{format, vec};
use core::cmp::min;

use zune_core::bytestream::ZByteReaderTrait;
use zune_core::colorspace::ColorSpace;
use zune_core::log::{error, trace, warn};

use crate::JpegDecoder;
use crate::bitstream::BitStream;
use crate::components::SampleRatios;
use crate::decoder::MAX_COMPONENTS;
use crate::errors::DecodeErrors;
use crate::marker::Marker;

impl<T: ZByteReaderTrait> JpegDecoder<T> {
    /// Check for existence of DC and AC Huffman Tables
    pub(crate) fn check_tables(&self) -> Result<(), DecodeErrors> {
        // check that dc and AC tables exist outside the hot path
        for component in &self.components {
            let _ = &self
                .dc_huffman_tables
                .get(component.dc_huff_table)
                .as_ref()
                .ok_or_else(|| {
                    DecodeErrors::HuffmanDecode(format!(
                        "No Huffman DC table for component {:?} ",
                        component.component_id
                    ))
                })?
                .as_ref()
                .ok_or_else(|| {
                    DecodeErrors::HuffmanDecode(format!(
                        "No DC table for component {:?}",
                        component.component_id
                    ))
                })?;

            let _ = &self
                .ac_huffman_tables
                .get(component.ac_huff_table)
                .as_ref()
                .ok_or_else(|| {
                    DecodeErrors::HuffmanDecode(format!(
                        "No Huffman AC table for component {:?} ",
                        component.component_id
                    ))
                })?
                .as_ref()
                .ok_or_else(|| {
                    DecodeErrors::HuffmanDecode(format!(
                        "No AC table for component {:?}",
                        component.component_id
                    ))
                })?;
        }
        Ok(())
    }

    /// Decode MCUs and carry out post processing.
    ///
    /// This is the main decoder loop for the library, the hot path.
    ///
    /// Because of this, we pull in some very crazy optimization tricks hence readability is a pinch
    /// here.
    #[allow(
        clippy::similar_names,
        clippy::too_many_lines,
        clippy::cast_possible_truncation
    )]
    #[inline(never)]
    pub(crate) fn decode_mcu_ycbcr_baseline(
        &mut self,
        dct_coefs: &mut [Vec<i16>; MAX_COMPONENTS],
    ) -> Result<(), DecodeErrors> {
        // check dc and AC tables
        self.check_tables()?;

        let (mcu_width, mcu_height) = {
            let (mut mcu_width, mut mcu_height);

            if self.is_interleaved {
                // set upsampling functions
                self.set_upsampling();

                mcu_width = self.min_mcu_w;
                mcu_height = self.min_mcu_h;
            } else {
                // For non-interleaved images( (1*1) subsampling)
                // number of MCU's are the widths (+7 to account for paddings) divided bu 8.
                mcu_width = usize::from(self.info.width).div_ceil(8);
                mcu_height = usize::from(self.info.height).div_ceil(8);
            }
            if self.is_interleaved
                && self.input_colorspace.num_components() > 1
                && self.options.jpeg_get_out_colorspace().num_components() == 1
                && (self.sub_sample_ratio == SampleRatios::V
                    || self.sub_sample_ratio == SampleRatios::HV)
            {
                // For a specific set of images, e.g interleaved,
                // when converting from YcbCr to grayscale, we need to
                // take into account mcu height since the MCU decoding needs to take
                // it into account for padding purposes and the post processor
                // parses two rows per mcu width.
                //
                // set coeff to be 2 to ensure that we increment two rows
                // for every mcu processed also
                mcu_height = mcu_height
                    .checked_mul(self.max_vertical_samp.usize())
                    .and_then(|h| h.checked_div(self.max_horizontal_samp.usize()))
                    .ok_or(DecodeErrors::FormatStatic("MCU height overflow"))?;
                self.coeff = 2;
            }

            if self.input_colorspace.num_components() > self.components.len() {
                let msg = format!(
                    " Expected {} number of components but found {}",
                    self.input_colorspace.num_components(),
                    self.components.len()
                );
                return Err(DecodeErrors::Format(msg));
            }

            if self.input_colorspace == ColorSpace::Luma && self.is_interleaved {
                warn!("Grayscale image with down-sampled component, resetting component details");

                self.reset_params();

                mcu_width = usize::from(self.info.width).div_ceil(8);
                mcu_height = usize::from(self.info.height).div_ceil(8);
            }

            (mcu_width, mcu_height)
        };

        let mut stream = BitStream::new();

        let comp_len = self.components.len();

        for (pos, comp) in self.components.iter_mut().enumerate() {
            // Allocate only needed components.
            //
            // For special colorspaces i.e YCCK and CMYK, just allocate all of the needed
            // components.
            if min(
                self.options
                    .jpeg_get_out_colorspace()
                    .num_components()
                    .saturating_sub(1),
                pos,
            ) == pos
                || comp_len == 4
            // Special colorspace
            {
                // allocate enough space to hold a whole MCU width
                // this means we should take into account sampling ratios
                // `*8` is because each MCU spans 8 widths.
                let len = comp
                    .width_stride
                    .checked_mul(comp.vertical_samp.usize())
                    .and_then(|l| l.checked_mul(8))
                    .ok_or(DecodeErrors::FormatStatic("Component buffer size overflow"))?;

                comp.needed = true;
                comp.raw_coeff = vec![0; len];
            } else {
                comp.needed = false;
            }
        }

        for curr_mcu_row in 0..mcu_height {
            // Report if we have no more bytes
            // This may generate false negatives since we over-read bytes
            // hence that why 37 is chosen(we assume if we over-read more than 37 bytes, we have a problem)
            if stream.overread_by > 37
            // favourite number :)
            {
                if self.options.strict_mode() {
                    return Err(DecodeErrors::FormatStatic("Premature end of buffer"));
                }

                error!("Premature end of buffer");
                break;
            }
            // decode a whole MCU width,
            // this takes into account interleaved components.
            if self.decode_mcu_width(mcu_width, &mut stream, curr_mcu_row, dct_coefs)? {
                warn!("Got terminate signal, will not process further");
                return Ok(());
            }
        }
        // it may happen that some images don't have the whole buffer
        // so we can't panic in case of that
        // assert_eq!(pixels_written, pixels.len());

        trace!("Finished decoding image");

        Ok(())
    }
    /// Decode one row of MCUs into the component coefficient buffers.
    fn decode_mcu_width(
        &mut self,
        mcu_width: usize,
        stream: &mut BitStream,
        curr_mcu_row: usize,
        dct_coefs: &mut [Vec<i16>; MAX_COMPONENTS],
    ) -> Result<bool, DecodeErrors> {
        for curr_mcu_col in 0..mcu_width {
            // iterate over components
            for (comp_idx, (comp, coefs)) in self
                .components
                .iter_mut()
                .zip(dct_coefs.iter_mut())
                .enumerate()
            {
                let dc_table = self
                    .dc_huffman_tables
                    .get(comp.dc_huff_table)
                    .and_then(Option::as_ref)
                    .ok_or_else(|| {
                        DecodeErrors::HuffmanDecode(format!(
                            "No DC Huffman table for component {comp_idx}"
                        ))
                    })?;
                let ac_table = self
                    .ac_huffman_tables
                    .get(comp.ac_huff_table)
                    .and_then(Option::as_ref)
                    .ok_or_else(|| {
                        DecodeErrors::HuffmanDecode(format!(
                            "No AC Huffman table for component {comp_idx}"
                        ))
                    })?;

                // A component contributes `horizontal_samp x vertical_samp` blocks
                // to each MCU, stored in the component's own raster block grid.
                let h_samp = comp.horizontal_samp.usize();
                let v_samp = comp.vertical_samp.usize();
                let total_blocks = coefs.len() / 64;
                // Blocks per row of this component's raster block grid, and the
                // index of this MCU's top-left block within it.
                let mcu_origin = mcu_width.checked_mul(h_samp).and_then(|comp_block_w| {
                    let row = curr_mcu_row.checked_mul(v_samp)?;
                    let col = curr_mcu_col.checked_mul(h_samp)?;
                    Some((comp_block_w, row, col))
                });

                for v in 0..v_samp {
                    for h in 0..h_samp {
                        let block = mcu_origin
                            .and_then(|(comp_block_w, row, col)| {
                                let idx = row
                                    .checked_add(v)?
                                    .checked_mul(comp_block_w)?
                                    .checked_add(col)?
                                    .checked_add(h)?;
                                let start_idx = idx.checked_mul(64)?;
                                coefs.get_mut(start_idx..start_idx.checked_add(64)?)
                            })
                        .ok_or_else(|| {
                            DecodeErrors::MCUError(format!(
                                "Block (row {curr_mcu_row}, col {curr_mcu_col}, v {v}, h {h}) out of bounds for component {comp_idx} ({total_blocks} blocks)"
                            ))
                        })?;

                        stream.decode_mcu_block(
                            &mut self.stream,
                            dc_table,
                            ac_table,
                            block,
                            &mut comp.dc_pred,
                        )?;
                    }
                }
            }

            self.todo = self.todo.saturating_sub(1);
            // After all interleaved components, that's an MCU
            // handle stream markers
            //
            // In some corrupt images, it may occur that header markers occur in the stream.
            // The spec EXPLICITLY FORBIDS this, specifically, in
            // routine F.2.2.5  it says
            // `The only valid marker which may occur within the Huffman coded data is the RSTm marker.`
            //
            // But libjpeg-turbo allows it because of some weird reason. so I'll also
            // allow it because of some weird reason.
            if let Some(m) = stream.marker {
                if m == Marker::EOI {
                    // acknowledge and ignore EOI marker.
                    stream.marker.take();
                    trace!("Found EOI marker");
                    // Google Introduced the Ultra-HD image format which is basically
                    // stitching two images into one container.
                    // They basically separate two images via a EOI and SOI marker
                    // so let's just ensure if we ever see EOI, we never read past that
                    // ever.
                    // https://github.com/google/libultrahdr
                    stream.seen_eoi = true;
                } else if let Marker::RST(_) = m {
                    if self.todo == 0 {
                        self.handle_rst(stream)?;
                    }
                } else {
                    if self.options.strict_mode() {
                        return Err(DecodeErrors::Format(format!(
                            "Marker {m:?} found where not expected"
                        )));
                    }
                    error!("Marker `{m:?}` Found within Huffman Stream, possibly corrupt jpeg");
                    self.parse_marker_inner(m)?;
                    if m == Marker::SOS {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }
    /// Handle an expired restart interval, or do nothing when restarts are disabled.
    ///
    /// This routine is shared with progressive decoding.
    #[cold]
    pub(crate) fn handle_rst(&mut self, stream: &mut BitStream) -> Result<(), DecodeErrors> {
        self.todo = if self.restart_interval != 0 {
            self.restart_interval
        } else {
            usize::MAX
        };

        if let Some(marker) = stream.marker {
            // Found a marker
            // Read stream and see what marker is stored there
            match marker {
                Marker::RST(_) => {
                    // reset stream
                    stream.reset();
                    // Initialize dc predictions to zero for all components
                    self.components.iter_mut().for_each(|x| x.dc_pred = 0);
                    // Start iterating again. from position.
                }
                Marker::EOI => {
                    // silent pass
                }
                _ => {
                    return Err(DecodeErrors::MCUError(format!(
                        "Marker {marker:?} found in bitstream, possibly corrupt jpeg"
                    )));
                }
            }
        }
        Ok(())
    }
}

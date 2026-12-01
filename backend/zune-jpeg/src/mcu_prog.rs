/*
 * Copyright (c) 2023.
 *
 * This software is free software;
 *
 * You can redistribute it or modify it under terms of the MIT, Apache License or Zlib license
 */

//!Routines for progressive decoding
/*
This file is needlessly complicated,

It is that way to ensure we don't burn memory anyhow

Memory is a scarce resource in some environments, I would like this to be viable
in such environments

Half of the complexity comes from the jpeg spec, because progressive decoding,
is one hell of a ride.

*/
use alloc::string::ToString;
use alloc::vec::Vec;
use alloc::{format, vec};

use zune_core::bytestream::{ZByteReaderTrait, ZReader};
use zune_core::colorspace::ColorSpace;
use zune_core::log::{error, warn};

use crate::bitstream::BitStream;
use crate::components::{ComponentID, SampleRatios};
use crate::decoder::{JpegDecoder, MAX_COMPONENTS};
use crate::errors::DecodeErrors;
use crate::errors::DecodeErrors::Format;
use crate::headers::{parse_huffman, parse_sos};
use crate::marker::Marker;
use crate::sample_factor::SampleFactor;

impl<T: ZByteReaderTrait> JpegDecoder<T> {
    /// Decode a progressive image
    ///
    /// This routine decodes a progressive image, stopping if it finds any error.
    #[allow(
        clippy::needless_range_loop,
        clippy::cast_sign_loss,
        clippy::redundant_else,
        clippy::too_many_lines
    )]
    #[inline(never)]
    pub(crate) fn decode_mcu_ycbcr_progressive(
        &mut self,
        dct_coefs: &mut [Vec<i16>; MAX_COMPONENTS],
    ) -> Result<(), DecodeErrors> {
        let mut mcu_height;

        // memory location for decoded pixels for components
        // Delnegend: no this is actually the pre-dequantized DCT coefficients
        let block = dct_coefs;

        let mut mcu_width;

        let mut seen_scans: usize = 1;

        if self.input_colorspace == ColorSpace::Luma && self.is_interleaved {
            warn!("Grayscale image with down-sampled component, resetting component details");
            self.reset_params();
        }

        if self.is_interleaved {
            // this helps us catch component errors.
            self.set_upsampling();
        }
        if self.is_interleaved {
            mcu_width = self.min_mcu_w;
            mcu_height = self.min_mcu_h;
        } else {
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

        mcu_width = mcu_width
            .checked_mul(64)
            .ok_or(DecodeErrors::FormatStatic("MCU width overflow"))?;

        if self.input_colorspace.num_components() > self.components.len() {
            let msg = format!(
                " Expected {} number of components but found {}",
                self.input_colorspace.num_components(),
                self.components.len()
            );
            return Err(DecodeErrors::Format(msg));
        }
        for (comp, coefs) in self
            .components
            .iter()
            .zip(block.iter_mut())
            .take(self.input_colorspace.num_components())
        {
            let len = mcu_width
                .checked_mul(comp.vertical_samp.usize())
                .and_then(|v| v.checked_mul(comp.horizontal_samp.usize()))
                .and_then(|v| v.checked_mul(mcu_height))
                .ok_or(DecodeErrors::FormatStatic(
                    "Coefficient buffer size overflow",
                ))?;

            *coefs = vec![0; len];
        }

        let mut stream = BitStream::new_progressive(
            self.succ_high,
            self.succ_low,
            self.spec_start,
            self.spec_end,
        );

        // there are multiple scans in the stream, this should resolve the first scan
        self.parse_entropy_coded_data(&mut stream, block)?;

        // extract marker
        let mut marker = stream
            .marker
            .take()
            .ok_or(DecodeErrors::FormatStatic("Marker missing where expected"))?;

        // if marker is EOI, we are done, otherwise continue scanning.
        //
        // In case we have a premature image, we print a warning or return
        // an error, depending on the strictness of the decoder, so there
        // is that logic to handle too
        'eoi: while marker != Marker::EOI {
            match marker {
                Marker::DHT => {
                    parse_huffman(self)?;
                }
                Marker::SOS => {
                    parse_sos(self)?;

                    stream.update_progressive_params(
                        self.succ_high,
                        self.succ_low,
                        self.spec_start,
                        self.spec_end,
                    );

                    // after every SOS, marker, parse data for that scan.
                    self.parse_entropy_coded_data(&mut stream, block)?;
                    // extract marker, might either indicate end of image or we continue
                    // scanning(hence the continue statement to determine).
                    match get_marker(&mut self.stream, &mut stream) {
                        Ok(marker_n) => {
                            marker = marker_n;
                            seen_scans = seen_scans.saturating_add(1);
                            if seen_scans > self.options.jpeg_get_max_scans() {
                                return Err(DecodeErrors::Format(format!(
                                    "Too many scans, exceeded limit of {}",
                                    self.options.jpeg_get_max_scans()
                                )));
                            }

                            stream.reset();
                            continue 'eoi;
                        }
                        Err(msg) => {
                            if self.options.strict_mode() {
                                return Err(msg);
                            }
                            error!("{msg:?}");
                            break 'eoi;
                        }
                    }
                }
                Marker::EOI => {
                    break 'eoi;
                }
                // A stray restart marker between scans: safe to ignore.
                Marker::RST(_) => {}
                // APPn/COM/DRI/... are legal between scans; parse/skip and keep going.
                other => {
                    self.parse_marker_inner(other)?;
                }
            }

            match get_marker(&mut self.stream, &mut stream) {
                Ok(marker_n) => {
                    marker = marker_n;
                }
                Err(e) => {
                    if self.options.strict_mode() {
                        return Err(e);
                    }
                    error!("{e}");
                }
            }
        }

        Ok(())
    }

    /// Decode the current progressive scan into the component coefficient buffers.
    #[allow(clippy::too_many_lines, clippy::cast_sign_loss)]
    fn parse_entropy_coded_data(
        &mut self,
        stream: &mut BitStream,
        buffer: &mut [Vec<i16>; MAX_COMPONENTS],
    ) -> Result<(), DecodeErrors> {
        stream.reset();
        self.components.iter_mut().for_each(|x| x.dc_pred = 0);
        // A scan starts a fresh restart sequence.
        self.todo = if self.restart_interval != 0 {
            self.restart_interval
        } else {
            usize::MAX
        };

        if usize::from(self.num_scans) > self.input_colorspace.num_components() {
            return Err(Format(format!(
                "Number of scans {} cannot be greater than number of components, {}",
                self.num_scans,
                self.input_colorspace.num_components()
            )));
        }

        if self.num_scans == 1 {
            // Safety checks
            if self.spec_end != 0 && self.spec_start == 0 {
                return Err(DecodeErrors::FormatStatic(
                    "Can't merge DC and AC corrupt jpeg",
                ));
            }
            // non interleaved data, process one block at a time in trivial scanline order

            let k = self.z_order[0];

            let Some(comp) = self.components.get(k) else {
                return Err(DecodeErrors::Format(format!(
                    "Cannot find component {k}, corrupt image"
                )));
            };
            let blocks_per_row = comp.width_stride / 8;
            let dc_pos = comp.dc_huff_table & (MAX_COMPONENTS - 1);
            let ac_pos = comp.ac_huff_table;

            let (mcu_width, mcu_height);

            if comp.component_id == ComponentID::Y
                && (comp.vertical_samp.u8() != 1 || comp.horizontal_samp.u8() != 1)
                || !self.is_interleaved
            {
                // For Y channel  or non interleaved scans ,
                // mcu's is the image dimensions divided by 8
                mcu_width = usize::from(self.info.width.div_ceil(8));
                mcu_height = usize::from(self.info.height.div_ceil(8));
            } else {
                // For other channels, in an interleaved mcu, number of MCU's
                // are determined by some weird maths done in headers.rs->parse_sos()
                mcu_width = self.min_mcu_w;
                mcu_height = self.min_mcu_h;
            }

            for i in 0..mcu_height {
                for j in 0..mcu_width {
                    // libjpeg checks for a pending restart before decoding each
                    // MCU, so the end of a scan is never mistaken for one.
                    if self.restart_interval != 0 {
                        if self.todo == 0 {
                            self.handle_rst_main(stream)?;
                        }
                        self.todo = self.todo.saturating_sub(1);
                    }

                    if self.spec_start != 0 && self.succ_high == 0 && stream.eob_run > 0 {
                        // handle EOB runs here.
                        stream.eob_run = stream.eob_run.saturating_sub(1);
                        continue;
                    }
                    let start = i
                        .checked_mul(blocks_per_row)
                        .and_then(|v| v.checked_add(j))
                        .and_then(|v| v.checked_mul(64))
                        .ok_or(DecodeErrors::FormatStatic(
                            "Progressive block index overflow (corrupt JPEG)",
                        ))?;

                    let data: &mut [i16; 64] = buffer
                        .get_mut(k)
                        .and_then(|blocks| blocks.get_mut(start..start.checked_add(64)?))
                        .ok_or_else(|| {
                            DecodeErrors::MCUError(format!(
                                "Progressive block {start} out of bounds for component {k} (corrupt JPEG)"
                            ))
                        })?
                        .try_into()
                        .map_err(|_| DecodeErrors::FormatStatic("Invalid coefficient block length"))?;

                    if self.spec_start == 0 {
                        let pos = dc_pos;
                        let dc_table = self
                            .dc_huffman_tables
                            .get(pos)
                            .ok_or(DecodeErrors::FormatStatic(
                                "No huffman table for DC component",
                            ))?
                            .as_ref()
                            .ok_or(DecodeErrors::FormatStatic(
                                "Huffman table at index  {} not initialized",
                            ))?;

                        let dc_pred = &mut self
                            .components
                            .get_mut(k)
                            .ok_or(DecodeErrors::FormatStatic("Component missing"))?
                            .dc_pred;

                        if self.succ_high == 0 {
                            // first scan for this mcu
                            stream.decode_prog_dc_first(
                                &mut self.stream,
                                dc_table,
                                &mut data[0],
                                dc_pred,
                            )?;
                        } else {
                            // refining scans for this MCU
                            stream.decode_prog_dc_refine(&mut self.stream, &mut data[0])?;
                        }
                    } else {
                        let pos = ac_pos;
                        let ac_table = self
                            .ac_huffman_tables
                            .get(pos)
                            .ok_or_else(|| {
                                DecodeErrors::Format(format!(
                                    "No huffman table for component:{pos}"
                                ))
                            })?
                            .as_ref()
                            .ok_or_else(|| {
                                DecodeErrors::Format(format!(
                                    "Huffman table at index  {pos} not initialized"
                                ))
                            })?;

                        if self.succ_high == 0 {
                            debug_assert!(stream.eob_run == 0, "EOB run is not zero");

                            stream.decode_mcu_ac_first(&mut self.stream, ac_table, data)?;
                        } else {
                            // refinement scan
                            stream.decode_mcu_ac_refine(&mut self.stream, ac_table, data)?;
                        }
                    }
                }
            }
        } else {
            if self.spec_end != 0 {
                return Err(DecodeErrors::HuffmanDecode(
                    "Can't merge dc and AC corrupt jpeg".to_string(),
                ));
            }
            // process scan n elements in order

            // Do the error checking with allocs here.
            // Make the one in the inner loop free of allocations.
            let scan_components = usize::from(self.num_scans);
            if scan_components > self.z_order.len() {
                return Err(DecodeErrors::Format(format!(
                    "Number of scans {scan_components} exceeds supported components"
                )));
            }
            for &n in self.z_order.iter().take(scan_components) {
                let Some(component) = self.components.get(n) else {
                    return Err(DecodeErrors::Format(format!(
                        "Cannot find component {n}, corrupt image"
                    )));
                };
                let _ = self
                    .dc_huffman_tables
                    .get(component.dc_huff_table)
                    .ok_or_else(|| {
                        DecodeErrors::Format(format!(
                            "No huffman table for component:{}",
                            component.dc_huff_table
                        ))
                    })?
                    .as_ref()
                    .ok_or_else(|| {
                        DecodeErrors::Format(format!(
                            "Huffman table at index  {} not initialized",
                            component.dc_huff_table
                        ))
                    })?;
            }
            // Interleaved scan

            // Components shall not be interleaved in progressive mode, except for
            // the DC coefficients in the first scan for each component of a progressive frame.
            for i in 0..self.min_mcu_h {
                for j in 0..self.min_mcu_w {
                    if self.restart_interval != 0 {
                        if self.todo == 0 {
                            self.handle_rst_main(stream)?;
                        }
                        self.todo = self.todo.saturating_sub(1);
                    }

                    // process scan n elements in order
                    for &n in self.z_order.iter().take(scan_components) {
                        let component = self
                            .components
                            .get_mut(n)
                            .ok_or(DecodeErrors::FormatStatic("Component missing"))?;
                        let coefs = buffer
                            .get_mut(n)
                            .ok_or(DecodeErrors::FormatStatic("Coefficient buffer missing"))?;
                        let huff_table = self
                            .dc_huffman_tables
                            .get(component.dc_huff_table)
                            .ok_or(DecodeErrors::FormatStatic("No huffman table for component"))?
                            .as_ref()
                            .ok_or(DecodeErrors::FormatStatic(
                                "Huffman table at index not initialized",
                            ))?;

                        for v_samp in 0..component.vertical_samp.usize() {
                            for h_samp in 0..component.horizontal_samp.usize() {
                                let position = j
                                    .checked_mul(component.horizontal_samp.usize())
                                    .and_then(|x| x.checked_add(h_samp))
                                    .zip(
                                        i.checked_mul(component.vertical_samp.usize())
                                            .and_then(|y| y.checked_add(v_samp))
                                            .and_then(|y| y.checked_mul(component.width_stride)),
                                    )
                                    .and_then(|(x2, y2s)| x2.checked_add(y2s / 8))
                                    .and_then(|v| v.checked_mul(64))
                                    .ok_or(DecodeErrors::FormatStatic(
                                        "Progressive block index overflow (corrupt JPEG)",
                                    ))?;

                                let data = coefs.get_mut(position).ok_or_else(|| {
                                    DecodeErrors::MCUError(format!(
                                        "Progressive block {position} out of bounds for component {n} (corrupt JPEG)"
                                    ))
                                })?;

                                if self.succ_high == 0 {
                                    stream.decode_prog_dc_first(
                                        &mut self.stream,
                                        huff_table,
                                        data,
                                        &mut component.dc_pred,
                                    )?;
                                } else {
                                    stream.decode_prog_dc_refine(&mut self.stream, data)?;
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Restart handling for progressive scans: if the restart interval expired,
    /// make sure the RST marker is located (those bytes may sit between the
    /// bit-reader's position and the marker) before resetting the DC predictors.
    fn handle_rst_main(&mut self, stream: &mut BitStream) -> Result<(), DecodeErrors> {
        if self.todo == 0 {
            if stream.marker.is_none() && !stream.seen_eoi {
                // At a restart boundary the remaining bits are just padding to
                // the next byte; discard them and let the bit reader find the
                // RST marker (refill() sets `marker` when it hits 0xFF Dn).
                stream.reset();
                stream.refill(&mut self.stream)?;
            }

            if stream.marker.is_none() && self.restart_interval != 0 && !stream.seen_eoi {
                let start = self.stream.position()?;
                if let Ok(marker) = get_marker(&mut self.stream, stream) {
                    let end = self.stream.position()?;
                    stream.marker = Some(marker);
                    warn!(
                        "{} extraneous bytes before marker {marker:?}",
                        end.saturating_sub(start)
                    );
                } else {
                    warn!("RST marker was not found where expected, image may be garbled");
                }
            }

            self.handle_rst(stream)?;
        }
        Ok(())
    }

    /// Normalize sampling parameters for a grayscale image.
    pub(crate) fn reset_params(&mut self) {
        /*
        Apparently, grayscale images which can be down sampled exists, which is weird in the sense
        that it has one component Y, which is not usually down sampled.

        This means some calculations will be wrong, so for that we explicitly reset params
        for such occurrences, warn and reset the image info to appear as if it were
        a non-sampled image to ensure decoding works
        */
        self.max_horizontal_samp = SampleFactor::One;
        self.options = self.options.jpeg_set_out_colorspace(ColorSpace::Luma);
        self.max_vertical_samp = SampleFactor::One;
        self.sub_sample_ratio = SampleRatios::None;
        self.is_interleaved = false;
        if let Some(comp) = self.components.first_mut() {
            comp.vertical_samp = SampleFactor::One;
            comp.width_stride = usize::from(self.info.width).next_multiple_of(8);
            comp.horizontal_samp = SampleFactor::One;
        }
    }
}

///Get a marker from the bit-stream.
///
/// This reads until it gets a marker or end of file is encountered
fn get_marker<T>(reader: &mut ZReader<T>, stream: &mut BitStream) -> Result<Marker, DecodeErrors>
where
    T: ZByteReaderTrait,
{
    if let Some(marker) = stream.marker {
        stream.marker = None;
        return Ok(marker);
    }

    // read until we get a marker

    while !reader.eof()? {
        let marker = reader.read_u8_err()?;

        if marker == 255 {
            let mut r = reader.read_u8_err()?;
            // 0xFF 0XFF(some images may be like that)
            while r == 0xFF {
                r = reader.read_u8_err()?;
            }

            if r != 0 {
                return Marker::from_u8(r)
                    .ok_or_else(|| DecodeErrors::Format(format!("Unknown marker 0xFF{r:X}")));
            }
        }
    }
    Err(DecodeErrors::ExhaustedData)
}

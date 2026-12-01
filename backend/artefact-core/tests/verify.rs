//! End-to-end decode regression test (native replacement for `scripts/verify.sh`).
//!
//! Decodes small committed fixtures through the public `Artefact` solver and
//! checks the reconstructed pixels. Fixtures are `cjpeg` encodings of a
//! synthetic image with four saturated 32x32 blocks:
//!   red (16..48,16..48), green (64..96,16..48),
//!   blue (16..48,56..88), yellow (64..96,56..88)
//! on a gradient background, at 128x96.

use std::path::PathBuf;

use artefact_core::{Artefact, JpegSource};

/// Resolve a committed fixture by name.
fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// Check JPEG XL encoding preserves eight- and sixteen-bit RGB samples.
#[test]
fn jpeg_xl_roundtrips_eight_and_sixteen_bit_rgb() {
    let pixels8 = vec![0, 1, 255, 17, 128, 254, 42, 73, 199, 255, 0, 33];
    let image8 = artefact_core::image::RgbImage::from_raw(2, 2, pixels8.clone()).unwrap();
    let mut encoded8 = std::io::Cursor::new(Vec::new());
    artefact_core::encode_image(
        &image8.into(),
        artefact_core::OutputFormat::Jxl,
        &mut encoded8,
    )
    .unwrap();
    let encoded8 = encoded8.into_inner();
    let decoded8 = jxl_oxide::JxlImage::read_with_defaults(encoded8.as_slice()).unwrap();
    assert_eq!((decoded8.width(), decoded8.height()), (2, 2));
    assert_eq!(
        decoded8.image_header().metadata.bit_depth.bits_per_sample(),
        8
    );
    let render8 = decoded8.render_frame(0).unwrap();
    let mut stream8 = render8.stream();
    assert_eq!(stream8.channels(), 3);
    let mut output8 = vec![0_u8; pixels8.len()];
    assert_eq!(stream8.write_to_buffer(&mut output8), pixels8.len());
    assert_eq!(output8, pixels8);

    let pixels16 = vec![
        0, 1, 65535, 257, 32768, 65534, 42, 12345, 54321, 65535, 0, 256,
    ];
    let image16 = artefact_core::image::ImageBuffer::<artefact_core::image::Rgb<u16>, _>::from_raw(
        2,
        2,
        pixels16.clone(),
    )
    .unwrap();
    let mut encoded16 = std::io::Cursor::new(Vec::new());
    artefact_core::encode_image(
        &image16.into(),
        artefact_core::OutputFormat::Jxl,
        &mut encoded16,
    )
    .unwrap();
    let encoded16 = encoded16.into_inner();
    let decoded16 = jxl_oxide::JxlImage::read_with_defaults(encoded16.as_slice()).unwrap();
    assert_eq!((decoded16.width(), decoded16.height()), (2, 2));
    assert_eq!(
        decoded16
            .image_header()
            .metadata
            .bit_depth
            .bits_per_sample(),
        16
    );
    let render16 = decoded16.render_frame(0).unwrap();
    let mut stream16 = render16.stream();
    assert_eq!(stream16.channels(), 3);
    let mut output16 = vec![0_u16; pixels16.len()];
    assert_eq!(stream16.write_to_buffer(&mut output16), pixels16.len());
    assert_eq!(output16, pixels16);
}

/// Check JPEG XL rejects images with empty dimensions.
#[test]
fn jpeg_xl_rejects_empty_dimensions() {
    let image8 = artefact_core::image::RgbImage::new(0, 2);
    let image16 =
        artefact_core::image::ImageBuffer::<artefact_core::image::Rgb<u16>, Vec<u16>>::new(2, 0);
    assert!(
        artefact_core::encode_image(
            &image8.into(),
            artefact_core::OutputFormat::Jxl,
            &mut std::io::Cursor::new(Vec::new())
        )
        .is_err()
    );
    assert!(
        artefact_core::encode_image(
            &image16.into(),
            artefact_core::OutputFormat::Jxl,
            &mut std::io::Cursor::new(Vec::new())
        )
        .is_err()
    );
}

/// Process a named JPEG fixture through the public API.
fn try_process(name: &str) -> Result<artefact_core::image::RgbImage, String> {
    let path = fixture(name);
    Artefact::default()
        .source(JpegSource::File(path.display().to_string()))
        .process()
        .map_err(|e| format!("{name}: {e}"))
}

/// Compute the largest absolute difference between corresponding RGB channels.
fn channel_dist(a: (u8, u8, u8), b: (u8, u8, u8)) -> u32 {
    i32::from(a.0)
        .abs_diff(i32::from(b.0))
        .max(i32::from(a.1).abs_diff(i32::from(b.1)))
        .max(i32::from(a.2).abs_diff(i32::from(b.2)))
}

/// Verify reconstructed saturated color blocks.
#[test]
fn reconstructs_color_blocks() {
    // (fixture, tolerance) - higher tolerance for the more subsampled chroma
    let cases = [
        ("baseline_444.jpg", 40u32),
        ("baseline_422.jpg", 50),
        ("baseline_420.jpg", 60),
        ("baseline_411.jpg", 70),
        ("progressive_420.jpg", 60),
        ("restart_420.jpg", 60),
        ("progressive_restart_420.jpg", 60),
    ];

    for (name, tol) in cases {
        let img = try_process(name).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(img.dimensions(), (128, 96), "{name}: dimensions");

        let expect = [
            ("red", (32, 32), (255, 0, 0)),
            ("green", (80, 32), (0, 255, 0)),
            ("blue", (32, 72), (0, 0, 255)),
            ("yellow", (80, 72), (255, 255, 0)),
        ];
        for (label, (x, y), rgb) in expect {
            let px = img.get_pixel(x, y);
            let got = (px[0], px[1], px[2]);
            let d = channel_dist(got, rgb);
            assert!(
                d <= tol,
                "{name}: {label} block at ({x},{y}) = {got:?}, expected ~{rgb:?} (max channel diff {d} > {tol})"
            );
        }
    }
}

/// Verify grayscale JPEGs produce equal RGB channels.
#[test]
fn grayscale_stays_gray() {
    let img = try_process("gray.jpg").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(img.dimensions(), (128, 96));
    // No chroma: R, G and B must track each other closely.
    for (x, y) in [(10, 10), (32, 32), (80, 72), (120, 90)] {
        let px = img.get_pixel(x, y);
        let spread = px.0.iter().max().unwrap() - px.0.iter().min().unwrap();
        assert!(spread <= 4, "gray.jpg: ({x},{y}) spread {spread} in {px:?}");
    }
}

/// Verify sixteen-bit output retains fractional solver precision.
#[test]
fn sixteen_bit_output_preserves_fractional_precision() {
    for name in ["baseline_444.jpg", "gray.jpg"] {
        let path = fixture(name);
        let artefact = Artefact::default().source(JpegSource::File(path.display().to_string()));
        let eight = artefact.process().unwrap();
        let sixteen = artefact.process_16().unwrap();
        assert_eq!(eight.dimensions(), sixteen.dimensions());
        assert!(sixteen.as_raw().iter().any(|v| v % 257 != 0), "{name}");
        for (&a, &b) in eight.as_raw().iter().zip(sixteen.as_raw()) {
            // 16-bit rounds, so values very close to the next integer can cross it.
            assert!(b >= u16::from(a) * 257 && u32::from(b) <= (u32::from(a) + 1) * 257);
        }
    }
}

/// Verify corrupt JPEG input returns an error instead of panicking.
#[test]
fn corrupt_input_is_an_error_not_a_panic() {
    // Truncated baseline: must return an error rather than panic/garbage.
    let bytes = std::fs::read(fixture("baseline_420.jpg")).unwrap();
    let truncated = bytes[..bytes.len() / 2].to_vec();
    let result = Artefact::default()
        .source(JpegSource::Buffer(truncated))
        .iterations(artefact_core::ValueCollection::ForAll(1))
        .process();
    assert!(result.is_err(), "truncated JPEG should fail to decode");
}

/// One-off dev harness: with the solver disabled (`iterations = 0`), our
/// dequant + IDCT + YCbCr->RGB must reproduce libjpeg's (`djpeg`) decode of the
/// same file, which validates the vendored `zune-jpeg` coefficient extraction
/// against a reference implementation. Only meaningful for full-resolution
/// components (4:4:4 / grayscale) where upsampling does not differ.
///
/// Skipped when `djpeg` is not installed (e.g. CI). Only compiled for the
/// production `simd` pipeline: the scalar reference's `From` scrambles
/// its init (see `pipeline/tests.rs`), so it cannot be compared directly.
/// Compare decoded fixture output with libjpeg when its tools are available.
#[cfg(feature = "simd")]
#[test]
fn matches_libjpeg_reference_when_available() {
    use std::process::Command;

    if Command::new("djpeg").arg("-version").output().is_err() {
        eprintln!("skipping: djpeg not found");
        return;
    }

    let cases: &[(&str, &[&str])] = &[
        ("baseline_444.jpg", &[]),
        ("progressive_444.jpg", &[]),
        ("gray.jpg", &["-grayscale"]),
    ];

    for (name, extra) in cases {
        let ours = Artefact::default()
            .source(JpegSource::File(fixture(name).display().to_string()))
            .weight(artefact_core::ValueCollection::ForAll(0.0))
            .pweight(artefact_core::ValueCollection::ForAll(0.0))
            .iterations(artefact_core::ValueCollection::ForAll(0))
            .process()
            .unwrap_or_else(|e| panic!("{name}: {e}"));

        let ref_path = std::env::temp_dir().join(format!("artefact-ref-{name}.pnm"));
        let status = Command::new("djpeg")
            .args(*extra)
            .arg("-outfile")
            .arg(&ref_path)
            .arg(fixture(name))
            .status()
            .expect("run djpeg");
        assert!(status.success(), "{name}: djpeg failed");

        let reference = read_pnm(&std::fs::read(&ref_path).expect("read reference"));
        let _ = std::fs::remove_file(&ref_path);

        assert_eq!(
            (
                usize::try_from(ours.width()).unwrap_or(0),
                usize::try_from(ours.height()).unwrap_or(0),
            ),
            (reference.0, reference.1),
            "{name}: dimensions"
        );

        let mut max_diff = 0u8;
        for (a, b) in ours.pixels().zip(reference.2.iter()) {
            for c in 0..3 {
                max_diff = max_diff.max(a[c].abs_diff(b[c]));
            }
        }
        // float IDCT vs libjpeg's integer IDCT: a couple of LSBs is expected.
        assert!(
            max_diff <= 4,
            "{name}: diverges from libjpeg by {max_diff} (> 4)"
        );
        println!("{name}: max diff vs djpeg = {max_diff}");
    }
}

/// Minimal P5/P6 reader (djpeg output), avoiding an extra `image` format.
/// Parse a binary PNM image into dimensions and RGB pixels.
#[cfg(feature = "simd")]
fn read_pnm(data: &[u8]) -> (usize, usize, Vec<[u8; 3]>) {
    let mut pos = 0usize;
    let mut token = || {
        while data.get(pos).is_some_and(u8::is_ascii_whitespace) {
            pos = pos.saturating_add(1);
        }
        if data.get(pos) == Some(&b'#') {
            while data.get(pos).is_some_and(|&b| b != b'\n') {
                pos = pos.saturating_add(1);
            }
            while data.get(pos).is_some_and(u8::is_ascii_whitespace) {
                pos = pos.saturating_add(1);
            }
        }
        let start = pos;
        while data.get(pos).is_some_and(|b| !b.is_ascii_whitespace()) {
            pos = pos.saturating_add(1);
        }
        std::str::from_utf8(data.get(start..pos).unwrap_or_default())
            .unwrap_or_default()
            .to_string()
    };

    let magic = token();
    let w: usize = token().parse().unwrap_or(0);
    let h: usize = token().parse().unwrap_or(0);
    let _max = token();
    pos = pos.saturating_add(1); // single whitespace after maxval

    let pixels = w.saturating_mul(h);
    let mut out = Vec::with_capacity(pixels);
    if magic == "P5" {
        let end = pos.saturating_add(pixels);
        for &g in data.get(pos..end).unwrap_or_default() {
            out.push([g, g, g]);
        }
    } else {
        let end = pos.saturating_add(pixels.saturating_mul(3));
        for px in data.get(pos..end).unwrap_or_default().as_chunks::<3>().0 {
            out.push([px[0], px[1], px[2]]);
        }
    }
    (w, h, out)
}

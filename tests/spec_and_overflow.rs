//! Regression tests for:
//! 1. Checked dimension arithmetic in `encode`, `encode_alloc`, `decode`, and `decode_alloc`
//!    (preventing `width * height * channels` from panicking in debug or wrapping around to `0`
//!    on 32-bit/64-bit targets, e.g. `0x8000_0000 * 0x8000_0000 * 4 == 0 mod 2^64`).
//! 2. QOI specification compliance: never emitting 2 consecutive `QOI_OP_INDEX` chunks to the
//!    same index (and preventing pixel corruption in `encode_range` when `index[0x35]` already
//!    holds a colliding color).
//! 3. Updating `index[53]` when the very first decoded chunk is `QOI_OP_RUN` (issue #11).

use rapid_qoi::{Colors, DecodeError, EncodeError, Pixel, Qoi};

#[test]
fn overflowing_dimensions_return_error_instead_of_wrapping_or_panicking() {
    // On 64-bit targets, 0x8000_0000 * 0x8000_0000 * 4 == 2^64 == 0 (mod 2^64).
    // On 32-bit targets, it also overflows `usize`.
    let mut header_bytes = Vec::new();
    header_bytes.extend_from_slice(b"qoif");
    header_bytes.extend_from_slice(&0x8000_0000u32.to_be_bytes());
    header_bytes.extend_from_slice(&0x8000_0000u32.to_be_bytes());
    header_bytes.push(4); // RGBA
    header_bytes.push(0); // sRGB
    header_bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);

    let mut out = [0u8; 64];
    assert_eq!(
        Qoi::decode(&header_bytes, &mut out).unwrap_err(),
        DecodeError::OutputIsTooSmall
    );
    assert_eq!(
        Qoi::decode_alloc(&header_bytes).unwrap_err(),
        DecodeError::OutputIsTooSmall
    );

    let huge = Qoi {
        width: 0x8000_0000,
        height: 0x8000_0000,
        colors: Colors::SrgbLinA,
    };
    let mut enc_out = [0u8; 64];
    assert_eq!(
        huge.encode(&[], &mut enc_out).unwrap_err(),
        EncodeError::NotEnoughPixelData
    );
    assert_eq!(
        huge.encode_alloc(&[]).unwrap_err(),
        EncodeError::NotEnoughPixelData
    );
}

#[test]
fn encoder_does_not_emit_consecutive_identical_index_chunks() {
    // QOI spec: "A valid encoder must not issue 2 or more consecutive QOI_OP_INDEX
    // chunks to the same index. QOI_OP_RUN should be used instead."
    let qoi = Qoi {
        width: 3,
        height: 1,
        colors: Colors::SrgbLinA,
    };
    let pixels = [
        0, 0, 0, 0, // slot 0 is [0,0,0,0] -> QOI_OP_INDEX(0) (0x00)
        0, 0, 0, 0, // repeat -> must be QOI_OP_RUN(1) (0xC0), not a second 0x00
        10, 20, 30, 255,
    ];
    let encoded = qoi.encode_alloc(&pixels).expect("encode");
    assert_eq!(&encoded[14..16], &[0x00, 0xC0]);

    let (decoded_hdr, decoded) = Qoi::decode_alloc(&encoded).expect("decode");
    assert_eq!(decoded_hdr.width, 3);
    assert_eq!(decoded, pixels);
}

#[test]
fn encode_range_run1_with_colliding_slot_0x35_preserves_pixels() {
    // `[64, 0, 0, 255]` hashes to `(64*3 + 255*11) % 64 == 53 == 0x35`, colliding with `[0, 0, 0, 255]`.
    let mut index = [[0u8; 4]; 64];
    let colliding = [64u8, 0, 0, 255];
    assert_eq!(<[u8; 4] as Pixel>::hash(&colliding), 0x35);
    index[0x35] = colliding;

    let mut px_prev = [0u8, 0, 0, 255];
    let mut run = 0usize;
    let pixels = [
        0u8, 0, 0, 255, // matches px_prev -> run = 1
        10, 20, 30, 255, // flushes run = 1
    ];
    let mut encoded_chunk = [0u8; 32];
    let written = Qoi::encode_range::<4>(
        &mut index,
        &mut px_prev,
        &mut run,
        &pixels,
        &mut encoded_chunk,
    )
    .expect("encode_range");

    let mut dec_index = [colliding; 64];
    let mut dec_prev = [0u8, 0, 0, 255];
    let mut dec_run = 0usize;
    let mut decoded_pixels = [0u8; 8];
    Qoi::decode_range::<4>(
        &mut dec_index,
        &mut dec_prev,
        &mut dec_run,
        &encoded_chunk[..written],
        &mut decoded_pixels,
    )
    .expect("decode_range");

    assert_eq!(decoded_pixels, pixels);
}

#[test]
fn initial_qoi_op_run_populates_index_slot_53() {
    // Issue #11: `[RUN 1, RGB 10 20 30, INDEX 53]` must decode the 3rd pixel as
    // opaque black `[0, 0, 0, 255]` rather than zeroed `[0, 0, 0, 0]`.
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"qoif");
    bytes.extend_from_slice(&3u32.to_be_bytes());
    bytes.extend_from_slice(&1u32.to_be_bytes());
    bytes.push(4); // RGBA
    bytes.push(0); // sRGB
    bytes.push(0xC0); // QOI_OP_RUN (1 pixel of initial [0, 0, 0, 255])
    bytes.extend_from_slice(&[0xFE, 10, 20, 30]); // QOI_OP_RGB
    bytes.push(53); // QOI_OP_INDEX(53)
    bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);

    let (_hdr, decoded) = Qoi::decode_alloc(&bytes).expect("decode_alloc");
    assert_eq!(
        decoded,
        vec![
            0, 0, 0, 255, // pixel 0 from RUN 1
            10, 20, 30, 255, // pixel 1 from RGB
            0, 0, 0, 255, // pixel 2 from INDEX 53
        ]
    );
}

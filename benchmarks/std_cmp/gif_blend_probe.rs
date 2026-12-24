#[derive(Clone, Copy, PartialEq)]
pub struct Rgba<T>(pub [T; 4]);

#[derive(Clone, Copy, PartialEq)]
enum DisposalMethod {
    Any,
    Keep,
    Background,
    Previous,
}

fn blend_and_dispose_pixel(
    dispose: DisposalMethod,
    previous: &mut Rgba<u8>,
    current: &mut Rgba<u8>,
) {
    // Instead of only checking the alpha channel, use a bitmask to check
    // the entire pixel and allow for better auto-vectorization.
    // Makes it about 5% to 10% faster
    const ALPHA_MASK: u32 = u32::from_ne_bytes([0, 0, 0, 255]);
    let pixel_alpha = u32::from_ne_bytes(current.0) & ALPHA_MASK;
    if pixel_alpha == 0 {
        *current = *previous;
    }

    match dispose {
        DisposalMethod::Any | DisposalMethod::Keep => {
            // do not dispose
            // (keep pixels from this frame)
            // note: the `Any` disposal method is underspecified in the GIF
            // spec, but most viewers treat it identically to `Keep`
            *previous = *current;
        }
        DisposalMethod::Background => {
            // restore to background color
            // (background shows through transparent pixels in the next frame)
            *previous = Rgba([0, 0, 0, 0]);
        }
        DisposalMethod::Previous => {
            // restore to previous
            // (dispose frames leaving the last none disposal frame)
        }
    }
}

pub fn blend_check(seed: u64) -> u64 {
    let mut acc = 0u64;
    let methods = [DisposalMethod::Any, DisposalMethod::Keep, DisposalMethod::Background, DisposalMethod::Previous];
    for i in 0..4 {
        let mut previous = Rgba([(seed % 256) as u8, 10, 20, 30]);
        let alpha = if seed % 2 == 0 { 0u8 } else { 200u8 };
        let mut current = Rgba([1, 2, 3, alpha]);
        blend_and_dispose_pixel(methods[i], &mut previous, &mut current);
        acc = acc.wrapping_mul(31).wrapping_add(previous.0[0] as u64).wrapping_add(previous.0[3] as u64 * 256);
        acc = acc.wrapping_mul(31).wrapping_add(current.0[0] as u64).wrapping_add(current.0[3] as u64 * 256);
    }
    acc
}

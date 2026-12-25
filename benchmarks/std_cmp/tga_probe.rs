fn expand_rgb15_to_rgb24(data: [u8; 2]) -> [u8; 3] {
    /// Converts a 5-bit unorm to a 8-bit unorm.
    /// This is equivalent to `round(x * 255 / 31)`.
    /// Source: https://rundevelopment.github.io/blog/fast-unorm-conversions#constants
    #[inline(always)]
    fn unorm5_to_unorm8(x: u16) -> u8 {
        debug_assert!(x <= 31);
        ((x * 2108 + 92) >> 8) as u8
    }

    let val = u16::from_le_bytes(data);
    [
        unorm5_to_unorm8(val & 0b11111),
        unorm5_to_unorm8((val >> 5) & 0b11111),
        unorm5_to_unorm8((val >> 10) & 0b11111),
    ]
}

pub fn expand_check(seed: u64) -> u64 {
    let lo = (seed % 256) as u8;
    let hi = ((seed / 256) % 256) as u8;
    let rgb = expand_rgb15_to_rgb24([lo, hi]);
    rgb[0] as u64 * 65536 + rgb[1] as u64 * 256 + rgb[2] as u64
}

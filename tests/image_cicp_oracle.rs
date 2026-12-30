pub fn probe() {
    use crate::traits::private::LayoutWithColor::*;
    use CicpColorPrimaries::*;
    for primaries in [
        SRgb,
        RgbM,
        RgbB,
        Bt601,
        Rgb240m,
        GenericFilm,
        Rgb2020,
        Xyz,
        SmpteRp431,
        SmpteRp432,
        Industry22,
        Unspecified,
    ] {
        let mut color = Cicp::SRGB.into_rgb();
        color.primaries = primaries;
        println!(
            "luma={primaries:?}|{:?}",
            color.derived_luminance().map(|r| r.map(f32::to_bits))
        );
        if !matches!(primaries, SRgb | Unspecified) {
            continue;
        }
        for from in [Rgb, Rgba, Luma, LumaAlpha] {
            for into in [Rgb, Rgba, Luma, LumaAlpha] {
                for pixels in [0, 1, 5, 257] {
                    let input: Vec<u8> = (0..pixels * from.channels())
                        .map(|n| (n * 47) as u8)
                        .collect();
                    let calls = std::cell::Cell::new(0);
                    let output = color.cast_pixels_by_layout::<u8, u16>(
                        &input,
                        &|| {
                            calls.set(calls.get() + 1);
                            [0.25, 0.5, 0.25]
                        },
                        from,
                        into,
                    );
                    println!(
                        "cast={primaries:?} {from:?} {into:?} {pixels} {} {}|{output:?}",
                        calls.get(),
                        output.capacity()
                    );
                }
            }
        }
    }
}

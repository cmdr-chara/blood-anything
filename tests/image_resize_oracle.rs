// Compiled with the pinned resize module to exercise the private alpha tests too.
use image::{imageops, DynamicImage, ImageBuffer, Pixel};
use image::{Luma, LumaA, Rgb, Rgba};
use pic_scale_safe::*;
use std::ops::{AddAssign, BitXor};

include!("alpha.rs");

fn main() {
    fn premultiply_la16(data: &mut [u16]) {
        pic_scale_safe::premultiply_la16(data, 16);
    }
    fn premultiply_rgba16(data: &mut [u16]) {
        pic_scale_safe::premultiply_rgba16(data, 16);
    }
    let src = ImageSize::new(2, 2);
    let dst = ImageSize::new(1, 1);
    macro_rules! sample {
        ($variant:ident, $pixel:ident, $ty:ty, $channels:literal, $scale:expr, $resize:ident $(, $depth:literal)? $(; $premultiply:ident)?) => {{
            let data: Vec<$ty> = (1..=4 * $channels)
                .map(|n| (n * 11) as $ty * $scale)
                .collect();
            let buffer = ImageBuffer::<$pixel<$ty>, _>::from_raw(2, 2, data.clone()).unwrap();
            let mut image = DynamicImage::$variant(buffer);
            let mut prepared = data.clone();
            $( $premultiply(&mut prepared); )?
            let resized = $resize(&prepared, src, dst, $($depth,)? ResamplingFunction::Bilinear).unwrap();
            image.resize(1, 3, imageops::FilterType::Triangle);
            let DynamicImage::$variant(output) = image else { unreachable!() };
            assert_eq!(output.dimensions(), (1, 1));
            println!("{}|{:?}|{:?}|{:?}|{:?}", stringify!($variant), data, prepared, resized, output.as_raw());
        }};
    }
    sample!(ImageLuma8, Luma, u8, 1, 1, resize_plane8);
    sample!(ImageLumaA8, LumaA, u8, 2, 1, resize_plane8_with_alpha; premultiply_la8);
    sample!(ImageRgb8, Rgb, u8, 3, 1, resize_rgb8);
    sample!(ImageRgba8, Rgba, u8, 4, 1, resize_rgba8; premultiply_rgba8);
    sample!(ImageLuma16, Luma, u16, 1, 257, resize_plane16, 16);
    sample!(ImageLumaA16, LumaA, u16, 2, 257, resize_plane16_with_alpha, 16; premultiply_la16);
    sample!(ImageRgb16, Rgb, u16, 3, 257, resize_rgb16, 16);
    sample!(ImageRgba16, Rgba, u16, 4, 257, resize_rgba16, 16; premultiply_rgba16);
    sample!(ImageLuma32F, Luma, f32, 1, 1.0 / 255.0, resize_plane_f32);
    sample!(ImageLumaA32F, LumaA, f32, 2, 1.0 / 255.0, resize_luma_alpha_f32; premultiply_luma_alpha_f32);
    sample!(ImageRgb32F, Rgb, f32, 3, 1.0 / 255.0, resize_rgb_f32);
    sample!(ImageRgba32F, Rgba, f32, 4, 1.0 / 255.0, resize_rgba_f32; premultiply_rgba_f32);

    macro_rules! alpha {
        ($variant:ident, $pixel:ident, $ty:ty, $channels:literal) => {
            for (w, h, changed) in [
                (0, 2, None),
                (2, 0, None),
                (3, 2, None),
                (3, 2, Some(0)),
                (3, 2, Some(2)),
                (3, 2, Some(5)),
            ] {
                let mut data = vec![7 as $ty; w * h * $channels + 1];
                for i in 0..w * h {
                    data[i * $channels] = i as $ty;
                    if Some(i) == changed {
                        data[(i + 1) * $channels - 1] = <$ty>::MAX;
                    }
                }
                *data.last_mut().unwrap() = 99;
                let buf = ImageBuffer::<$pixel<$ty>, _>::from_raw(w as u32, h as u32, data.clone())
                    .unwrap();
                let ok = has_constant_alpha_integer(&buf);
                println!("{}|{w}|{h}|{data:?}|{ok}", stringify!($variant));
            }
        };
    }
    alpha!(ImageLumaA8, LumaA, u8, 2);
    alpha!(ImageRgba8, Rgba, u8, 4);
    alpha!(ImageLumaA16, LumaA, u16, 2);
    alpha!(ImageRgba16, Rgba, u16, 4);
}

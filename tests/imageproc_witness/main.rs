use image::{GenericImageView, GrayImage, Luma, Pixel, Rgb};
use imageproc::{
    binary_descriptors::brief::{brief, TestPair},
    stats::{peak_signal_to_noise_ratio, root_mean_squared_error},
    corners::{corners_fast12, corners_fast9, fast_corner_score, Fast},
    definitions::{Clamp, Image},
    integral_image::integral_image,
    point::Point,
};
use num::Num;
use std::marker::PhantomData;

// The Python harness extracts private items from the pinned checkout so
// these expectations execute the same Rust bodies as the translated crate.
include!("private.rs");

fn main() {
    println!("{}", include_str!("manual.blood"));
    column();
    circle();
    extra();
    clamp();
    channels();
    scalar_map();
    pixel_map();
    mse();
}

fn column() {
    let src = GrayImage::from_fn(35, 35, |x, y| Luma([((x * 4 + y * 3) % 256) as u8]));
    let sum = integral_image::<Luma<u8>, u32>(&src);
    println!("test \"external reads\" {{\n provide {{ BaFfi }} {{");
    for (name, ty, n, data) in [
        ("img", "u8", 35, format!("{:?}", src.as_raw())),
        ("summed", "u32", 36, format!("{:?}", sum.as_raw())),
    ] {
        println!("let {name} = Ext_image__ImageBuffer<Ext_image__Luma<{ty}>, Vec<{ty}>> {{ width: {n}, height: {n}, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}, data: {data} }}");
    }
    for x in [0, 1, 34] {
        let c = Column {
            image: &src,
            column: x,
        };
        println!("let col{x} = Column {{ image: img.clone(), column: {x} }}");
        for i in [0, 1, 17, 34] {
            let v = c.get(i).to_bits();
            println!("assert distance_transform__Column_____get(col{x}, {i}).to_bits() == {v}u64");
            println!("assert BaTrait_distance_transform_Source.get(col{x}, move {i}u64).to_bits() == {v}u64");
        }
        println!(
            "assert intersection<Column>(col{x}, 1, 34) == {:?}f64",
            intersection(&c, 1, 34)
        );
        for y in [0, 17, 34] {
            for r in [0, 1, 4] {
                println!(
                    "assert intensity_centroid(img, {x}, {y}, {r}).to_bits() == {}u32",
                    intensity_centroid(&src, x, y, r).to_bits()
                );
                println!(
                    "assert local_pixel_average(summed, {x}, {y}, {r}) == {}u8",
                    local_pixel_average(&sum, x, y, r)
                );
            }
        }
    }
    let keys = [Point::new(17, 17)];
    let pairs = (0..128)
        .map(|i| TestPair {
            p0: Point::new(i % 31, 3),
            p1: Point::new(13, 4),
        })
        .collect();
    let (desc, _) = brief(&src, &keys, 128, Some(&pairs)).unwrap();
    let d = desc[0].bits[0];
    println!("let pairs = Vec.with_capacity<TestPair>(128)\nfor i in 0u32..128u32 {{ pairs.push(TestPair {{ p0: Point<u32> {{ x: i % 31, y: 3 }}, p1: Point<u32> {{ x: 13, y: 4 }} }}) }}");
    println!("let descriptors = (try brief_impl(summed, [Point<u32> {{ x: 17, y: 17 }}], pairs, 128)).ok().unwrap_or([])");
    println!("assert descriptors.len() == 1\nassert descriptors[0].bits[0].0 == {}u64\nassert descriptors[0].bits[0].1 == {}u64",d as u64,d>>64);
    assert!(brief(&src, &keys, 17, Some(&vec![])).is_err());
    println!("assert (try brief_impl(summed, [], [], 17)).is_err()\n}}\n}}");
}

fn circle() {
    println!("test \"fast and haar\" {{");
    for seed in 0..4 {
        let src = GrayImage::from_fn(11, 10, |x, y| {
            Luma([match seed {
                0 => {
                    if x == 5 && y == 5 {
                        0
                    } else {
                        255
                    }
                }
                1 => {
                    if x == 4 && y == 5 {
                        255
                    } else {
                        0
                    }
                }
                2 => ((x * 47 + y * 67 + 3 * x * y) % 256) as u8,
                _ => 33,
            }])
        });
        let sum = integral_image::<Luma<u8>, u32>(&src);
        for (name, ty, w, h, data) in [
            ("img", "u8", 11, 10, format!("{:?}", src.as_raw())),
            ("summed", "u32", 12, 11, format!("{:?}", sum.as_raw())),
        ] {
            println!("let {name}{seed} = Ext_image__ImageBuffer<Ext_image__Luma<{ty}>, Vec<{ty}>> {{ width: {w}, height: {h}, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}, data: {data} }}");
        }
        let p = unsafe { get_circle(&src, 5, 5, -1, -2, -3, -4) };
        println!("let ring{seed} = get_circle(img{seed}, 5, 5, -1, -2, -3, -4)");
        for (i, v) in p.iter().enumerate() {
            println!("assert ring{seed}[{i}] == {v}i16");
        }
        println!(
            "assert search_span(ring{seed}, 3, {{ (x: i16) -> bool => x > 70 }}) == {}",
            search_span(&p, 3, |x| *x > 70)
        );
        for t in [0, 12, 255] {
            for (k, expected) in [(9, corners_fast9(&src, t)), (12, corners_fast12(&src, t))] {
                let name = format!("out{seed}_{t}_{k}");
                println!(
                    "let {name} = corners_fast{k}(img{seed}, {t})\nassert {name}.len() == {}",
                    expected.len()
                );
                for (i, v) in expected.iter().enumerate() {
                    println!("assert {name}[{i}].x == {} && {name}[{i}].y == {} && {name}[{i}].score == {:?}f32",v.x,v.y,v.score);
                }
                for (x, y) in [
                    (0, 1),
                    (3, 3),
                    (4, 5),
                    (5, 5),
                    (7, 6),
                    (8, 7),
                    (u32::MAX, 0),
                ] {
                    let b = if k == 9 {
                        is_corner_fast9(&src, t, x, y)
                    } else {
                        is_corner_fast12(&src, t, x, y)
                    };
                    println!("assert is_corner_fast{k}(img{seed}, {t}, {x}, {y}) == {b}");
                    if b {
                        let score = fast_corner_score(
                            &src,
                            t,
                            x,
                            y,
                            if k == 9 { Fast::Nine } else { Fast::Twelve },
                        );
                        let variant = if k == 9 { "Nine" } else { "Twelve" };
                        println!("assert fast_corner_score(img{seed}, {t}, {x}, {y}, move Fast.{variant}) == {score}u8");
                    }
                }
            }
        }
        for (x, y) in [(0, 0), (3, 5), (11, 10)] {
            println!("assert read(summed{seed}, ({x}, {y})) == {}i32", unsafe {
                read(&sum, (x, y))
            });
        }
        use HaarFeatureType::*;
        for feature_type in [
            TwoRegionHorizontal,
            ThreeRegionHorizontal,
            TwoRegionVertical,
            ThreeRegionVertical,
            FourRegion,
        ] {
            for sign in [Sign::Positive, Sign::Negative] {
                let f = HaarFeature {
                    sign,
                    feature_type,
                    block_size: Size::new(2, 3),
                    left: 2,
                    top: 1,
                };
                for constructor in [
                    "haar__Size_T__new<Pixels>",
                    "haar__Size_T__new__haar__Pixels",
                ] {
                    println!("assert haar__HaarFeature_evaluate(HaarFeature {{ sign: .{sign:?}, feature_type: .{feature_type:?}, block_size: {constructor}(2, 3), left: 2, top: 1 }}, summed{seed}) == {}i32",f.evaluate(&sum));
                }
            }
        }
    }
    println!("}}");
}

impl Sink for [f64; 8] {
    fn len(&self) -> usize {
        8
    }
    fn put(&mut self, i: usize, v: f64) {
        self[i] = v;
    }
}
fn extra() {
    println!("struct SampleSink {{ result: [f64; 8] }}\nimpl BaTrait_distance_transform_Sink for SampleSink {{\nfn len(arg0: Self) -> u64 {{ 8u64 }}\nfn put(mut arg0: Self, move i: u64, move v: f64) -> () {{ arg0.result[i] = v }}\n}}\ntest \"column transform\" {{");
    let img = GrayImage::from_fn(4, 8, |x, y| {
        Luma([match x {
            0 => 0,
            1 => 1,
            2 => {
                if y == 7 {
                    1
                } else {
                    0
                }
            }
            _ => {
                if y == 1 || y == 6 {
                    1
                } else {
                    0
                }
            }
        }])
    });
    println!("let img = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{ width: 4, height: 8, _phantom: (), color: Ext_image__metadata__cicp__CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}, data: {:?} }}",img.as_raw());
    for x in 0..4 {
        let col = Column {
            image: &img,
            column: x,
        };
        let mut dst = [0f64; 8];
        distance_transform_1d_mut(&col, &mut dst, &mut LowerEnvelope::new(8));
        println!("let col{x} = Column {{ image: img.clone(), column: {x} }}\nlet dst{x} = SampleSink {{ result: [0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0] }}\nlet env{x} = distance_transform__LowerEnvelope_new(8)\ndistance_transform_1d_mut<Column, SampleSink>(col{x}, mut dst{x}, mut env{x})");
        for (i, v) in dst.iter().enumerate() {
            println!("assert dst{x}.result[{i}].to_bits() == {}u64", v.to_bits());
        }
    }
    let view = View3d {
        data: &mut [0f32; 24],
        lengths: [2, 3, 4],
    };
    println!("let data: Vec<f32> = Vec<f32>.filled(24, 0.0f32)\nlet arr = View3d<f32> {{ data: data, lengths: [2,3,4] }}");
    for i in 0..5 {
        for j in 0..6 {
            let b = contains_outer(&view, i, j);
            println!("assert contains_outer<f32>(arr,{i},{j}) == {b}\nassert contains_outer__f32(arr,{i},{j}) == {b}");
        }
    }
    println!("}}");
}

fn clamp() {
    println!("test \"convert reset\" {{");
    for n in 0..=9 {
        for m in [0usize, 3, 7, 9] {
            let mut acc = [i32::MIN, -1, 0, 3, 127, 254, 255, 256, i32::MAX];
            let mut dst = [37u8; 9];
            let tag = format!("{n}_{m}");
            println!(
                "let a{tag}: [i32; 9] = {:?}\nlet b{tag}: [u8; 9] = {:?}",
                acc, dst
            );
            clamp_and_reset::<Rgb<u8>, i32>(&mut acc[..n], &mut dst[..m], -73);
            println!("clamp_and_reset<u8, Ext_image__Rgb<u8>, i32>(mut a{tag}[0..{n}], mut b{tag}[0..{m}], move -73i32)");
            for i in 0..9 {
                println!(
                    "assert a{tag}[{i}] == {}i32 && b{tag}[{i}] == {}u8",
                    acc[i], dst[i]
                );
            }
        }
    }
    println!("}}");
}

fn channels() {
    println!("test \"accumulate channels\" {{");
    for (i, weight) in [-1.25f32, 0.0, 2.5].into_iter().enumerate() {
        for n in 0..=4 {
            let initial = [2.0f32, -7.5, 1.0, 99.0];
            let mut rgb = initial;
            let mut gray = initial;
            accumulate(&mut rgb[..n], &Rgb([0u8, 37, 255]), weight);
            accumulate(&mut gray[..n], &Luma([213u8]), weight);
            for (j, (function, pixel, mode, expected)) in [
                ("accumulate<u8, Ext_image__Rgb<u8>, f32>", "Rgb<u8> { field0: [0, 37, 255] }", "move ", rgb),
                ("accumulate<u8, Ext_image__Luma<u8>, f32>", "Luma<u8> { field0: [213] }", "move ", gray),
                ("accumulate__image__Luma_u8__f32", "Luma<u8> { field0: [213] }", "", gray),
            ].into_iter().enumerate() {
                let a = format!("a{i}_{n}_{j}");
                println!("let {a}: [f32; 4] = {initial:?}");
                println!("{function}(mut {a}[0..{n}], Ext_image__{pixel}, {mode}{weight:?}f32)");
                for (k, value) in expected.into_iter().enumerate() {
                    println!("assert {a}[{k}].to_bits() == {}u32", value.to_bits());
                }
            }
        }
    }
    println!("}}");
}

fn scalar_map() {
    println!("test \"scalar image constructor\" {{");
    // Include trailing storage. ImageBuffer::iter() traverses the whole
    // underlying buffer even when there are fewer logical pixels.
    for (i, (width, height, len)) in CASES.into_iter().enumerate() {
        let data = (0..len).map(|n| (n * 31) as u8).collect::<Vec<_>>();
        let src = image::RgbImage::from_vec(width, height, data.clone()).unwrap();
        let out = imageproc::map::map_subpixels(&src, |x| u16::from(x) * 3 + 10);
        println!(
            "let img{i} = Ext_image__ImageBuffer<Ext_image__Rgb<u8>, Vec<u8>> {{
                width: {width}, height: {height}, _phantom: (),
                color: Ext_image__metadata__cicp__CicpRgb {{
                    primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant
                }}, data: {data:?}
            }}
            let out{i} = map_subpixels<Ext_image__Rgb<u16>, u8, Ext_image__Rgb<u8>, u16>(
                img{i}, {{ (x: u8) -> u16 => x.to_u16() * 3u16 + 10u16 }}
            )"
        );
        println!("assert out{i}.width == {}", out.width());
        println!("assert out{i}.height == {}", out.height());
        println!("assert out{i}.data.len() == {}", out.as_raw().len());
        for (j, v) in out.as_raw().iter().enumerate() {
            println!("assert out{i}.data[{j}] == {v}u16");
        }
    }
    println!("}}");
}

const CASES: [(u32, u32, usize); 5] = [(0, 0, 0), (0, 4, 0), (1, 1, 3), (2, 3, 18), (2, 1, 10)];

fn pixel_map() {
    println!("test \"pixel map\" {{");
    for (i, (width, height, len)) in CASES.into_iter().enumerate() {
        let data = (0..len).map(|n| (n * 31) as u8).collect::<Vec<_>>();
        let src = image::RgbImage::from_vec(width, height, data.clone()).unwrap();
        let gray = imageproc::map::map_pixels(&src, |p| Luma([p[2]]));
        let color = imageproc::map::map_pixels(&gray, |p| Rgb([p[0], 17, 42]));
        let mixed = imageproc::map::map_pixels2(&src, &gray, |p, q| Rgb([p[1], q[0], p[0]]));
        println!(
            "let img{i} = Ext_image__ImageBuffer<Ext_image__Rgb<u8>, Vec<u8>> {{
                width: {width}, height: {height}, _phantom: (),
                color: Ext_image__metadata__cicp__CicpRgb {{
                    primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant
                }}, data: {data:?}
            }}
            let gray{i} = map_pixels<u8, Ext_image__Rgb<u8>, u8, Ext_image__Luma<u8>>(
                img{i}, {{ (x: Ext_image__Rgb<u8>) -> Ext_image__Luma<u8> =>
                    Ext_image__Luma<u8> {{ field0: [x.field0[2]] }}
                }}
            )
            let color{i} = map_pixels<u8, Ext_image__Luma<u8>, u8, Ext_image__Rgb<u8>>(
                gray{i}, {{ (x: Ext_image__Luma<u8>) -> Ext_image__Rgb<u8> =>
                    Ext_image__Rgb<u8> {{ field0: [x.field0[0], 17, 42] }}
                }}
            )
            let mixed{i} = map_pixels2<u8, Ext_image__Rgb<u8>, u8, Ext_image__Luma<u8>, u8, Ext_image__Rgb<u8>>(
                img{i}, gray{i}, {{ (p: Ext_image__Rgb<u8>, q: Ext_image__Luma<u8>) -> Ext_image__Rgb<u8> =>
                    Ext_image__Rgb<u8> {{ field0: [p.field0[1], q.field0[0], p.field0[0]] }}
                }}
            )"
        );
        use imageproc::map::*;
        for (channel, plane, restore) in [
            (
                "red",
                into_red_channel(&src),
                from_red_channel::<u8> as fn(&GrayImage) -> image::RgbImage,
            ),
            ("green", into_green_channel(&src), from_green_channel::<u8>),
            ("blue", into_blue_channel(&src), from_blue_channel::<u8>),
        ] {
            let restored = restore(&plane);
            println!("let {channel}{i} = into_{channel}_channel<u8>(img{i})");
            println!("let restored{channel}{i} = from_{channel}_channel<u8>({channel}{i})");
            for (prefix, values) in [("", plane.as_raw()), ("restored", restored.as_raw())] {
                let name = format!("{prefix}{channel}{i}");
                println!("assert {name}.width == {width}");
                println!("assert {name}.height == {height}");
                println!("assert {name}.data.len() == {}", values.len());
                for (j, v) in values.iter().enumerate() {
                    println!("assert {name}.data[{j}] == {v}u8");
                }
            }
        }
        for (name, values) in [
            ("gray", gray.as_raw()),
            ("color", color.as_raw()),
            ("mixed", mixed.as_raw()),
        ] {
            println!("assert {name}{i}.width == {width}");
            println!("assert {name}{i}.height == {height}");
            println!("assert {name}{i}.data.len() == {}", values.len());
            for (j, v) in values.iter().enumerate() {
                println!("assert {name}{i}.data[{j}] == {v}u8");
            }
        }
    }
    println!("}}");
    let a = GrayImage::new(1, 0);
    let b = GrayImage::new(0, 1);
    assert!(std::panic::catch_unwind(|| imageproc::map::map_pixels2(&a, &b, |p, _| p)).is_err());
    println!(
        r#"test "mismatched dimensions" {{
        let a = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{
            width: 1, height: 0, _phantom: (),
            color: Ext_image__metadata__cicp__CicpRgb {{
                primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant
            }}, data: []
        }}
        let b = Ext_image__ImageBuffer<Ext_image__Luma<u8>, Vec<u8>> {{
            width: 0, height: 1, _phantom: (), color: a.color, data: []
        }}
        let o = map_pixels2<u8, Ext_image__Luma<u8>, u8, Ext_image__Luma<u8>, u8, Ext_image__Luma<u8>>(
            a, b, {{ (p: Ext_image__Luma<u8>, q: Ext_image__Luma<u8>) -> Ext_image__Luma<u8> => p }}
        )
    }}"#
    );
}

fn mse() {
    println!("test \"mean squared error\" {{\n provide {{ BaFfi }} {{");
    let w = 5u32;
    let h = 4u32;
    let mk = |off: u8| {
        GrayImage::from_fn(w, h, |x, y| Luma([((x * 7 + y * 13 + x * y * 3) % 200) as u8 + off / 2]))
    };
    let a = mk(0);
    let b = mk(3);
    for (name, img) in [("msa", &a), ("msb", &b)] {
        println!(
            "let {name} = MseImage {{ width: {w}, height: {h}, data: {:?} }}",
            img.as_raw()
        );
    }
    let rmse = root_mean_squared_error(&a, &b);
    let psnr = peak_signal_to_noise_ratio(&a, &b);
    println!("let mrmse: f64 = root_mean_squared_error<MseImage, MseImage, u8, Ext_image__Luma<u8>>(msa, msb)");
    println!("assert mrmse.to_bits() == {}u64", rmse.to_bits());
    println!("let mpsnr: f64 = peak_signal_to_noise_ratio<MseImage, MseImage, u8, Ext_image__Luma<u8>>(msa.clone(), msb.clone())");
    // Blood lowers log10 as ln(x)/ln(10); compare with tolerance.
    println!("let mpd: f64 = mpsnr - {psnr}f64");
    println!("let mpabs: f64 = if mpd < 0.0f64 {{ 0.0f64 - mpd }} else {{ mpd }}");
    println!("assert mpabs < 0.000000001f64");
    println!("}}}}");
    // identical images: mse zero, rmse zero
    println!("test \"mean squared identical\" {{");
    println!(
        "let ia = MseImage {{ width: {w}, height: {h}, data: {:?} }}",
        a.as_raw()
    );
    println!("assert root_mean_squared_error<MseImage, MseImage, u8, Ext_image__Luma<u8>>(ia, ia).to_bits() == 0u64");
    println!("}}");
}

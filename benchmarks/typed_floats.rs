// Compare exact bits, or NaN with NaN, for functions built on float methods.
#[allow(dead_code, unused_imports, clippy::all)]
pub mod original {
    include!("float_helpers.rs");
}
use original::*;
use the_algorithms_rust::{
    ciphers, conversions, financial, graph, machine_learning, math, searching,
};

const SAMPLES: [f32; 17] = [
    0.0,
    -0.0,
    0.2,
    0.49999997,
    0.5,
    0.75,
    1.0,
    1.5,
    2.5,
    -0.5,
    -3.7,
    254.5,
    65535.4,
    1e12,
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
];

fn float32(call: &str, value: f32) {
    if value.is_nan() {
        println!("    assert ({call}).is_nan()");
    } else {
        println!("    assert ({call}).to_bits() == {}", value.to_bits());
    }
}

fn float64(call: &str, value: f64) {
    if value.is_nan() {
        println!("    assert ({call}).is_nan()");
    } else {
        println!("    assert ({call}).to_bits() == {}", value.to_bits());
    }
}

fn list(values: &[f64]) -> String {
    let items: Vec<_> = values.iter().map(|x| format!("{x:?}f64")).collect();
    format!("[{}]", items.join(", "))
}

fn result64<E>(call: &str, result: Result<f64, E>) {
    match result {
        Ok(x) => println!(
            "    assert match (try {call}) {{ .Ok(v) => v.to_bits() == {}, .Err(_) => false }}",
            x.to_bits()
        ),
        Err(_) => println!("    assert (try {call}).is_err()"),
    }
}

pub fn image() {
    macro_rules! nearest { ($($ty:ident),*) => { $(
        println!("test \"{} float rounding\" {{", stringify!($ty));
        for x in SAMPLES {
            let input = format!("f32.from_bits({})", x.to_bits());
            for (name, value) in [("nearest_from", <$ty>::nearest_from(x)), ("clamp_nearest_from", <$ty>::clamp_nearest_from(x))] {
                println!("    assert {}_{name}({input}) == {value}", stringify!($ty));
            }
        }
        println!("}}");
    )* } }
    nearest!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize);
    println!("test \"image float conversion\" {{");
    for x in SAMPLES {
        let input = format!("f32.from_bits({})", x.to_bits());
        float32(
            &format!("f32_clamp_nearest_from({input})"),
            f32::clamp_nearest_from(x),
        );
        float32(&format!("f32_nearest_from({input})"), f32::nearest_from(x));
        float64(
            &format!("f64_clamp_nearest_from({input})"),
            f64::clamp_nearest_from(x),
        );
        float64(&format!("f64_nearest_from({input})"), f64::nearest_from(x));
        float32(
            &format!("handle_nan_before_conversion({input})"),
            handle_nan_before_conversion(x),
        );
        println!(
            "    assert u8_from_primitive({input}) == {}",
            u8::from_primitive(x)
        );
        println!(
            "    assert u16_from_primitive({input}) == {}",
            u16::from_primitive(x)
        );
        println!(
            "    assert u8_transform({input}) == {}",
            <u8 as KernelTransformer<f32, u32>>::transform(x)
        );
        println!(
            "    assert u16_transform({input}) == {}",
            <u16 as KernelTransformer<f32, u32>>::transform(x)
        );
        println!(
            "    assert f32_to_({input}) == {}",
            <f32 as ToStorage<u16>>::to_(x)
        );
    }
    println!("}}\ntest \"image blur parameters\" {{");
    for (i, x) in [
        0.0f32, 0.16986434, 0.16986436, 0.5, 0.8, 1.0, 1.7, 2.0, 7.25, 100.0,
    ]
    .into_iter()
    .enumerate()
    {
        let prefix = "imageops__sample__GaussianBlurParameters";
        let input = format!("{x:?}f32");
        println!(
            "    assert {prefix}_kernel_size_from_sigma({input}) == {}",
            GaussianBlurParameters::kernel_size_from_sigma(x)
        );
        if x >= 0.5 {
            println!(
                "    assert {prefix}_round_to_nearest_odd({input}) == {}",
                GaussianBlurParameters::round_to_nearest_odd(x)
            );
        }
        let p = GaussianBlurParameters::new_from_sigma(x);
        println!("    let p{i} = {prefix}_new_from_sigma({input})");
        println!(
            "    assert p{i}.x_axis_kernel_size == {} && p{i}.y_axis_kernel_size == {} && p{i}.x_axis_sigma.to_bits() == {} && p{i}.y_axis_sigma.to_bits() == {}",
            p.x_axis_kernel_size,
            p.y_axis_kernel_size,
            p.x_axis_sigma.to_bits(),
            p.y_axis_sigma.to_bits()
        );
    }
    println!("}}\ntest \"image prepared sizes\" {{");
    for (i, (w, h)) in [(3, 5), (0, 7), (u32::MAX, u32::MAX)]
        .into_iter()
        .enumerate()
    {
        for (kind, color) in [
            ("L8", image::ColorType::L8),
            ("Rgb8", image::ColorType::Rgb8),
            ("Rgba16", image::ColorType::Rgba16),
            ("Rgb32F", image::ColorType::Rgb32F),
        ] {
            let bytes = u64::from(w) * u64::from(h);
            let bytes = u64::try_from(u128::from(bytes) * u128::from(color.bytes_per_pixel()))
                .unwrap_or(u64::MAX);
            println!(
                "    assert io__ImageLayout_total_bytes(io__ImageLayout_new({w}, {h}, ColorType.{kind})) == {bytes}"
            );
            println!(
                "    assert io__DecoderPreparedImage_total_bytes(DecoderPreparedImage {{ layout: io__ImageLayout_new({w}, {h}, ColorType.{kind}) }}) == {bytes}"
            );
        }
        if h < 10 {
            println!("    let f{i} = FarbfeldDecoder<u8> {{ width: {w}, height: {h}, reader: 0 }}");
            println!(
                "    assert match (try codecs__farbfeld__FarbfeldDecoder_R__prepare_image(mut f{i})) {{ .Ok(p) => p.layout.width == {w} && p.layout.height == {h} && p.layout.color is .Rgba16, .Err(_) => false }}"
            );
            println!("    let attrs{i}: Vec<(str, str)> = []");
            println!(
                "    let h{i} = HdrDecoder<u8> {{ r: 0, meta: HdrMetadata {{ width: {w}, height: {h}, orientation: ((1, 0), (0, 1)), exposure: .None, color_correction: .None, pixel_aspect_ratio: .None, custom_attributes: move attrs{i} }} }}"
            );
            println!(
                "    assert match (try codecs__hdr__decoder__HdrDecoder_R__prepare_image(mut h{i})) {{ .Ok(p) => p.layout.width == {w} && p.layout.height == {h} && p.layout.color is .Rgb32F, .Err(_) => false }}"
            );
        }
    }
    println!("}}\ntest \"image interpolation kernels and gcd\" {{");
    for (i, x) in [-2.5f32, -1.0, -0.25, 0.0, 0.5, 1.0, 1.5, 2.0, 3.0]
        .into_iter()
        .enumerate()
    {
        let input = format!("{x:?}f32");
        for (b, c) in [(0.0f32, 0.5f32), (0.25, 0.75)] {
            float32(
                &format!("bc_cubic_spline({input}, {b:?}f32, {c:?}f32)"),
                bc_cubic_spline(x, b, c),
            );
        }
        float32(&format!("catmullrom_kernel({input})"), catmullrom_kernel(x));
    }
    for (a, b) in [(0u32, 0u32), (1, 0), (12, 18), (48, 180), (17, 5)] {
        println!("    assert gcd({a}, {b}) == {}", gcd(a, b));
    }
    println!("}}");
}

pub fn json() {
    println!("test \"JSON f32 conversion\" {{");
    for (n, input) in [
        (
            N::PosInt(u64::MAX),
            "PosInt { field0: 18446744073709551615 }".to_owned(),
        ),
        (
            N::NegInt(-16_777_217),
            "NegInt { field0: -16777217 }".to_owned(),
        ),
        (N::Float(-0.0), "Float { field0: -0.0f64 }".to_owned()),
        (N::Float(0.1), "Float { field0: 0.1f64 }".to_owned()),
        (
            N::Float(f64::MAX),
            format!("Float {{ field0: f64.from_bits({}) }}", f64::MAX.to_bits()),
        ),
    ] {
        let call = format!("number__Number_as_f32(Number {{ n: N.{input} }})");
        match (JsonNumber { n }).as_f32() {
            Some(x) => println!(
                "    assert match {call} {{ .Some(v) => v.to_bits() == {}, .None => false }}",
                x.to_bits()
            ),
            None => println!("    assert {call}.is_none()"),
        }
    }
    println!("}}");
}

pub fn imageproc() {
    let a = [1.5f32, -2.0, 0.25, 3.0, 0.1, 7.0, -1.0, 8.5, 1e-3];
    let b = [0.0f32, 1.0, -4.5, 2.25, 0.3, 9.0, 1e4, -0.7, 6.0];
    println!("test \"projection matrix product\" {{\n    let out = mul3x3({a:?}, {b:?})");
    for (i, x) in mul3x3(a, b).into_iter().enumerate() {
        float32(&format!("out[{i}]"), x);
    }
    println!("}}");
}

pub fn algorithms() {
    println!("test \"color conversions\" {{");
    for (i, (r, g, b)) in [
        (0, 0, 0),
        (255, 255, 255),
        (255, 0, 0),
        (1, 254, 3),
        (12, 90, 200),
        (77, 77, 78),
    ]
    .into_iter()
    .enumerate()
    {
        let (c, m, y, k) = conversions::rgb_to_cmyk((r, g, b));
        println!(
            "    let c{i} = rgb_to_cmyk(({r}, {g}, {b}))\n    assert c{i}.0 == {c} && c{i}.1 == {m} && c{i}.2 == {y} && c{i}.3 == {k}"
        );
        let hsv = conversions::rgb_to_hsv(r, g, b).unwrap();
        println!(
            "    assert match (try rgb_to_hsv({r}, {g}, {b})) {{ .Ok(v) => v.hue.to_bits() == {} && v.saturation.to_bits() == {} && v.value.to_bits() == {}, .Err(_) => false }}",
            hsv.hue.to_bits(),
            hsv.saturation.to_bits(),
            hsv.value.to_bits()
        );
    }
    for (h, s, v) in [
        (0.0, 0.0, 0.0),
        (59.9, 1.0, 1.0),
        (120.0, 0.5, 0.7),
        (180.0, 0.3, 0.9),
        (300.0, 0.8, 0.2),
        (359.0, 1.0, 0.5),
        (361.0, 0.1, 0.1),
        (1.0, 1.1, 0.1),
        (1.0, 0.1, -0.1),
    ] {
        match conversions::hsv_to_rgb(h, s, v) {
            Ok(c) => println!(
                "    assert match (try hsv_to_rgb({h:?}, {s:?}, {v:?})) {{ .Ok(c) => c.red == {} && c.green == {} && c.blue == {}, .Err(_) => false }}",
                c.red, c.green, c.blue
            ),
            Err(_) => println!(
                "    assert (try hsv_to_rgb({h:?}, {s:?}, {v:?})).is_err() && (try conversions__rgb_hsv_conversion__Hsv_new({h:?}, {s:?}, {v:?})).is_err()"
            ),
        }
    }
    println!(
        "    assert match (try conversions__rgb_hsv_conversion__Hsv_new(360.0, 1.0, 0.0)) {{ .Ok(v) => v.hue == 360.0 && v.saturation == 1.0 && v.value == 0.0, .Err(_) => false }}"
    );
    println!("}}\ntest \"rounded values\" {{");
    for x in [0.0, 1.005, -2.345, 1e15, 12.3456] {
        float64(
            &format!("round_to_two_decimals({x:?})"),
            round_to_two_decimals(x),
        );
        float64(&format!("round({x:?})"), round(x));
    }
    use conversions::SpeedUnit::*;
    for x in [0.0, 100.0, -3.3] {
        for (from, to, a, b) in [
            (
                KilometersPerHour,
                MetersPerSecond,
                "KilometersPerHour",
                "MetersPerSecond",
            ),
            (Mach, Knot, "Mach", "Knot"),
            (MilesPerHour, SpeedOfLight, "MilesPerHour", "SpeedOfLight"),
        ] {
            float64(
                &format!("convert_speed({x:?}, SpeedUnit.{a}, SpeedUnit.{b})"),
                conversions::convert_speed(x, from, to),
            );
        }
    }
    println!("}}\ntest \"interest and depreciation\" {{");
    for (p, r, n) in [
        (10_000.0, 0.05, 3.0),
        (100.0, 0.0, 1.0),
        (550.0, 0.12, 0.5),
        (-1.0, 0.1, 1.0),
        (1.0, -0.1, 1.0),
        (1.0, 0.1, 0.0),
    ] {
        result64(
            &format!("compound_interest({p:?}, {r:?}, {n:?})"),
            financial::compound_interest(p, r, n),
        );
        result64(
            &format!("apr_interest({p:?}, {r:?}, {n:?})"),
            financial::apr_interest(p, r, n),
        );
        result64(
            &format!("equated_monthly_installments({p:?}, {r:?}, {})", n as u32),
            financial::equated_monthly_installments(p, r, n as u32),
        );
    }
    for (i, (years, cost, end)) in [
        (5, 1000.0, 100.0),
        (1, 10.0, 0.0),
        (0, 1.0, 0.0),
        (3, -1.0, 0.0),
        (3, 1.0, 2.0),
    ]
    .into_iter()
    .enumerate()
    {
        let call = format!("double_declining_balance_depreciation({years}, {cost:?}, {end:?})");
        match financial::double_declining_balance_depreciation(years, cost, end) {
            Ok(v) => {
                let tests: Vec<_> = v
                    .iter()
                    .enumerate()
                    .map(|(j, x)| format!(" && v[{j}].to_bits() == {}", x.to_bits()))
                    .collect();
                println!(
                    "    let d{i} = try {call}\n    assert match d{i} {{ .Ok(v) => v.len() == {}{}, .Err(_) => false }}",
                    v.len(),
                    tests.concat()
                );
            }
            Err(_) => println!("    assert (try {call}).is_err()"),
        }
    }
    println!("}}\ntest \"loss functions\" {{");
    let (a, b) = ([1.0, -1.0, 0.25, 3.5], [0.5, 0.9, -7.25, 3.0]);
    float64(
        &format!("hng_loss({}, {})", list(&a), list(&b)),
        machine_learning::hng_loss(&a, &b),
    );
    for delta in [0.1, 1.0, 5.0] {
        float64(
            &format!("huber_loss_2({}, {}, {delta:?})", list(&a), list(&b)),
            math::huber_loss(&a, &b, delta),
        );
    }
    for (margin, y) in [(0.0, 1.0), (1.5, -1.0), (-0.1, 1.0), (0.0, 0.5)] {
        result64(
            &format!(
                "average_margin_ranking_loss({}, {}, {margin:?}, {y:?})",
                list(&a),
                list(&b)
            ),
            machine_learning::average_margin_ranking_loss(&a, &b, margin, y),
        );
    }
    for values in [
        &[0.0, 1.0, 0.5][..],
        &[0.0, 1.1],
        &[-0.1],
        &[f64::MIN_POSITIVE],
    ] {
        println!(
            "    assert are_all_values_in_range({}) == {}",
            list(values),
            are_all_values_in_range(values)
        );
    }
    println!("    let e = exponential_linear_unit({}, 1.5)", list(&a));
    for (i, x) in math::exponential_linear_unit(&a.to_vec(), 1.5)
        .into_iter()
        .enumerate()
    {
        float64(&format!("e[{i}]"), x);
    }
    println!(
        "    let logits: Vec<f32> = [1.0f32, -2.5f32, 0.0f32, 3.25f32]\n    let s = softmax(move logits)"
    );
    for (i, x) in math::softmax(vec![1.0, -2.5, 0.0, 3.25])
        .into_iter()
        .enumerate()
    {
        float32(&format!("s[{i}]"), x);
    }
    println!("}}\ntest \"integration, selection and text\" {{");
    for n in [2, 10, 100] {
        float64(
            &format!(
                "simpsons_integration({{ (x: f64) -> f64 => x * x * x - 2.0 * x }}, -1.0, 2.5, {n})"
            ),
            math::simpsons_integration(|x| x * x * x - 2.0 * x, -1.0, 2.5, n),
        );
    }
    let data = [7, -3, 7, 0, 12, 5, -9];
    for k in 0..data.len() {
        let mut copy = data;
        let x = searching::quick_select(&mut copy, 0, 6, k);
        println!(
            "    let q{k}: [i32; 7] = {data:?}\n    assert quick_select(mut q{k}, 0, 6, {k}) == {x}"
        );
        println!(
            "    assert {}",
            copy.iter()
                .enumerate()
                .map(|(i, x)| format!("q{k}[{i}] == {x}"))
                .collect::<Vec<_>>()
                .join(" && ")
        );
    }
    for (text, shift) in [
        ("Hello, World!", 3),
        ("xyz é", 25),
        ("", 1),
        ("abc", -1),
        ("abc", 26),
    ] {
        match ciphers::caesar(text, shift) {
            Ok(s) => println!(
                "    assert match (try caesar({text:?}, {shift})) {{ .Ok(s) => s == {s:?}, .Err(_) => false }}"
            ),
            Err(_) => println!("    assert (try caesar({text:?}, {shift})).is_err()"),
        }
    }
    println!("}}\ntest \"centroid decomposition\" {{");
    let adj = vec![
        vec![],
        vec![2, 3],
        vec![1, 4, 5],
        vec![1, 6],
        vec![2],
        vec![2, 7],
        vec![3],
        vec![5],
    ];
    let mut tree = graph::CentroidDecomposition::new(7);
    tree.decompose_tree(&adj);
    let rows: Vec<_> = adj.iter().map(|r| format!("{r:?}")).collect();
    println!(
        "    let adj: Vec<Vec<u64>> = [{}]\n    let t = graph__centroid_decomposition__CentroidDecomposition_new(7)",
        rows.join(", ")
    );
    println!(
        "    graph__centroid_decomposition__CentroidDecomposition_decompose_tree(mut t, adj)\n    assert t.root == {}",
        tree.root
    );
    for (i, x) in tree.decomposition.iter().enumerate() {
        println!("    assert t.decomposition[{i}] == {x}");
    }
    println!("}}\ntest \"financial and geometric floating ports\" {{");
    for (i, rate) in [-0.2f64, 0.0, 0.05, 0.25].into_iter().enumerate() {
        let flows = [120.0, -40.0, 7.5, 300.0];
        let input = format!("{}, {rate:?}f64", list(&flows));
        float64(&format!("npv({input})"), financial::npv(&flows, rate));
        println!(
            "    let n{i} = npv_sensitivity({}, [{rate:?}f64])",
            list(&flows)
        );
        for (j, x) in financial::npv_sensitivity(&flows, &[rate]).iter().enumerate() {
            float64(&format!("n{i}[{j}]"), *x);
        }
    }
    for (i, rate) in [-0.2f64, 0.0, 0.05].into_iter().enumerate() {
        let flows = vec![100.0, -10.0, 25.0];
        let call = format!("present_value({rate:?}f64, {})", list(&flows));
        result64(&call, financial::present_value(rate, flows));
    }
    for (first, ratio, count) in [(1.0f64, 2.0f64, 10), (9.0, 2.5, 5), (10.0, 1.0, 3)] {
        float64(
            &format!("sum_of_geometric_progression({first:?}f64, {ratio:?}f64, {count})"),
            math::sum_of_geometric_progression(first, ratio, count),
        );
    }
    for (x, y) in [(vec![1.0f64, 2.0], vec![4.0f64, 6.0]), (vec![], vec![])] {
        float64(
            &format!("euclidean_distance({}, {})", list(&x), list(&y)),
            math::euclidean_distance(&x, &y),
        );
        let padded = [
            x.first().copied().unwrap_or(0.0),
            x.get(1).copied().unwrap_or(0.0),
            x.get(2).copied().unwrap_or(0.0),
        ];
        float64(
            &format!("vector_magnitude({padded:?})"),
            math::vector_magnitude(padded),
        );
    }
    println!(
        "    let points: Vec<(f64, f64)> = [(1.0f64, 2.0f64), (2.0f64, 3.0f64), (4.0f64, 5.0f64)]"
    );
    match machine_learning::linear_regression(vec![(1.0, 2.0), (2.0, 3.0), (4.0, 5.0)]) {
        Some((a, b)) => println!(
            "    assert match linear_regression(move points) {{ .Some(v) => v.0.to_bits() == {} && v.1.to_bits() == {}, .None => false }}",
            a.to_bits(), b.to_bits()
        ),
        None => println!("    assert linear_regression(move points).is_none()"),
    }
    println!("}}");
}

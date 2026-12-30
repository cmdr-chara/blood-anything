// Compare nested results of searches, text builders and numeric helpers element by element.
#[allow(dead_code, unused_imports, clippy::all)]
mod original {
    include!("search_helpers.rs");
}
use crate::typed_floats::original::{Projection as Matrix, TransformationClass};
use original::*;
use the_algorithms_rust::{
    backtracking, bit_manipulation, conversions, dynamic_programming, financial, general, geometry,
    machine_learning, math, string,
};

trait Same {
    fn same(&self, place: &str);
    fn ty() -> String;
}

macro_rules! plain { ($($ty:ty => $name:literal),*) => { $(
    impl Same for $ty {
        fn same(&self, place: &str) {
            println!("    assert {place} == {self:?}");
        }
        fn ty() -> String {
            $name.into()
        }
    }
)* } }
plain!(usize => "u64", u64 => "u64", u32 => "u32", u16 => "u16", i32 => "i32", bool => "bool", String => "str");

macro_rules! float { ($($ty:ident),*) => { $(
    impl Same for $ty {
        fn same(&self, place: &str) {
            if self.is_nan() {
                println!("    assert {place}.is_nan()");
            } else {
                println!("    assert {place}.to_bits() == {}", self.to_bits());
            }
        }
        fn ty() -> String {
            stringify!($ty).into()
        }
    }
)* } }
float!(f32, f64);

impl<T: Same> Same for Vec<T> {
    fn same(&self, place: &str) {
        println!("    assert {place}.len() == {}", self.len());
        for (i, x) in self.iter().enumerate() {
            x.same(&format!("{place}[{i}]"));
        }
    }
    fn ty() -> String {
        format!("Vec<{}>", T::ty())
    }
}

thread_local!(static NEXT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

fn name() -> String {
    format!("v{}", NEXT.replace(NEXT.get() + 1))
}

fn check<T: Same>(call: &str, value: T) {
    let v = name();
    println!("    let {v}: {} = {call}", T::ty());
    value.same(&v);
}

fn optional<T: Same>(call: &str, value: Option<T>) {
    match value {
        Some(x) => {
            let v = name();
            println!(
                "    let {v}: {} = match {call} {{ .Some(baValue) => baValue, .None => assert false }}",
                T::ty()
            );
            x.same(&v);
        }
        None => println!("    assert ({call}).is_none()"),
    }
}

fn fallible<T: Same, E>(call: &str, value: Result<T, E>) {
    match value {
        Ok(x) => {
            let v = name();
            println!(
                "    let {v}: {} = match (try {call}) {{ .Ok(baValue) => baValue, .Err(_) => assert false }}",
                T::ty()
            );
            x.same(&v);
        }
        Err(_) => println!("    assert (try {call}).is_err()"),
    }
}

fn given<T: Same + std::fmt::Debug>(value: &T) -> String {
    let v = name();
    println!("    let {v}: {} = {value:?}", T::ty());
    v
}

fn trigonometry() {
    use std::f64::consts::{FRAC_PI_2, PI};

    println!("test \"inclusive factorial products\" {{");
    for n in [-2, 0, 1, 2, 12, 21, 33] {
        let arg = crate::words(n as u128);
        let expected = crate::words(original::factorial(n) as u128);
        println!("    assert factorial_2({arg}) == {expected}");
    }
    println!("}}");

    println!("impl BaTrait_std_convert_Into<f64> for f64 {{ fn into_T(move x: f64) -> f64 {{ x }} }}");
    println!("layer QuietTrig: BaStderr {{ fn write(text: str) {{ assert false }} }}");
    println!("test \"trigonometric series and degree conversion\" {{");
    println!("    provide {{ QuietTrig }} {{");
    let tolerance = 1e-8;
    let functions: [(&str, fn(f64, f64) -> f64); 8] = [
        ("sine", math::sine),
        ("cosine", math::cosine),
        ("tan", math::tan),
        ("cotan", math::cotan),
        ("sine_no_radian_arg", math::sine_no_radian_arg),
        ("cosine_no_radian_arg", math::cosine_no_radian_arg),
        ("tan_no_radian_arg", math::tan_no_radian_arg),
        ("cotan_no_radian_arg", math::cotan_no_radian_arg),
    ];
    for (name, function) in functions {
        for x in [0.0, -0.0, 0.25, -1.0, FRAC_PI_2, PI, -2.25, 6.5, 45.0, -90.0, 180.0] {
            let expected = function(x, tolerance);
            let args = format!("{}, {}", bits(x), bits(tolerance));
            let mut calls = vec![format!("{name}<f64>({args})")];
            if !name.ends_with("_no_radian_arg") {
                calls.push(format!("{name}__f64({args})"));
            }
            if matches!(name, "sine" | "cosine") {
                let kind = i32::from(name == "sine");
                calls.push(format!("template<f64>({args}, {kind})"));
                calls.push(format!("template__f64({args}, {kind})"));
            }
            for call in calls {
                if expected.is_nan() {
                    println!("        assert {call}.is_nan()");
                } else {
                    println!("        assert {call}.to_bits() == {}u64", expected.to_bits());
                }
            }
        }
    }
    println!("    }}\n}}");
}

pub fn algorithms() {
    trigonometry();
    println!("test \"backtracking searches\" {{");
    for (n, k) in [(0, 0), (0, 1), (2, 3), (4, 0), (4, 2), (5, 3), (3, 3)] {
        fallible(
            &format!("generate_all_combinations({n}, {k})"),
            backtracking::generate_all_combinations(n, k),
        );
    }
    for n in 0..5 {
        check(
            &format!("generate_parentheses({n})"),
            backtracking::generate_parentheses(n),
        );
    }
    for (x, y, i, j) in [
        (1, 1, 0, 0),
        (2, 2, 0, 0),
        (5, 5, 0, 0),
        (3, 4, 0, 0),
        (5, 5, 5, 0),
    ] {
        optional(
            &format!("find_knight_tour({x}, {y}, {i}, {j})"),
            backtracking::find_knight_tour(x, y, i, j),
        );
    }
    for (case, edges) in [
        vec![],
        vec![(0, 1), (1, 2)],
        vec![(0, 1), (1, 2), (0, 2), (2, 3)],
    ]
    .into_iter()
    .enumerate()
    {
        let mut matrix = vec![vec![false; 4]; 4];
        for (a, b) in edges {
            matrix[a][b] = true;
            matrix[b][a] = true;
        }
        for colors in 1..4 {
            let start = [usize::MAX; 4];
            println!(
                "    let graph{case}{colors} = GraphColoring {{ adjacency_matrix: {matrix:?}, vertex_colors: {start:?}, solutions: [] }}\n    backtracking__graph_coloring__GraphColoring_find_colorings(mut graph{case}{colors}, 0, {colors})"
            );
            let found = backtracking::generate_colorings(matrix.clone(), colors)
                .unwrap_or_else(|_| panic!("valid graph"))
                .unwrap_or_default();
            found.same(&format!("graph{case}{colors}.solutions"));
            start
                .to_vec()
                .same(&format!("graph{case}{colors}.vertex_colors"));
        }
    }
    let open = vec![
        vec![true, false, true],
        vec![true, true, false],
        vec![false, true, true],
    ];
    let shut = vec![vec![true, false], vec![false, true]];
    for maze in [open, shut, vec![], vec![vec![true, true], vec![true]]] {
        let v = given(&maze);
        for (x, y) in [(0, 0), (1, 1), (0, 1), (3, 0)] {
            let call = format!("find_path_in_maze({v}, {x}, {y})");
            match backtracking::find_path_in_maze(&maze, x, y) {
                Ok(path) => optional(
                    &format!(
                        "(match (try {call}) {{ .Ok(baPath) => baPath, .Err(_) => assert false }})"
                    ),
                    path,
                ),
                Err(_) => println!("    assert (try {call}).is_err()"),
            }
        }
    }
    println!("}}\ntest \"text builders\" {{");
    for n in 0..5 {
        fallible(
            &format!("generate_gray_code({n})"),
            bit_manipulation::generate_gray_code(n),
        );
    }
    for n in [0u64, 7, 8, 255, 4096, u64::MAX] {
        check(
            &format!("decimal_to_octal({n})"),
            conversions::decimal_to_octal(n),
        );
    }
    for text in [
        "",
        "  ",
        "a",
        "aaabbc",
        "héé é",
        "日日本",
        "\u{1f642}\u{1f642}x",
        "11 1",
    ] {
        check(&format!("reverse({text:?})"), string::reverse(text));
        check(
            &format!("run_length_encoding({text:?})"),
            string::run_length_encoding(text),
        );
        for (other, len) in [
            ("", 0),
            ("a", 1),
            ("aabbbc", 6),
            ("éhé é", 8),
            ("日本日", 9),
        ] {
            fallible(
                &format!("hamming_distance_2({text:?}, {other:?})"),
                string::hamming_distance(text, other),
            );
            if text.len() == len {
                check(
                    &format!("hamming_distance_str({text:?}, {other:?})"),
                    bit_manipulation::hamming_distance_str(text, other),
                );
            }
        }
    }
    for digits in [
        vec![],
        vec![0],
        vec![84, 1],
        vec![1, 2, 3, 4, 5],
        vec![0, 84, 84, 84, 84],
    ] {
        check(&format!("base85_to_10({digits:?})"), base85_to_10(&digits));
    }
    for ch in "IVXLCDM".chars() {
        check(&format!("char_to_value({})", ch as u32), char_to_value(ch));
    }
    println!("}}\ntest \"integer tables\" {{");
    for (a, m) in [
        (3, 26),
        (-3, 26),
        (13, 26),
        (0, 7),
        (25, 26),
        (5, 1),
        (-40, 9),
    ] {
        optional(
            &format!("ciphers__hill_cipher__HillCipher_mod_inverse({a}, {m})"),
            HillCipher::mod_inverse(a, m),
        );
    }
    for matrix in [
        vec![vec![1, 3, 1], vec![1, 5, 1], vec![4, 2, 1]],
        vec![vec![7]],
        vec![vec![1, 2], vec![3]],
        vec![vec![], vec![]],
        vec![],
        vec![vec![9, 1, 1, 0]],
    ] {
        fallible(
            &format!("minimum_cost_path({matrix:?})"),
            dynamic_programming::minimum_cost_path(matrix),
        );
    }
    for (set, r) in [
        (vec![1, 2, 3, 4], 2),
        (vec![5, 5, -1], 3),
        (vec![1, 2], 3),
        (vec![4], 0),
    ] {
        let mut data = vec![0i32; r];
        let v = given(&data);
        check(
            &format!("list_subset({set:?}, {}, {r}, 0, mut {v}, 0)", set.len()),
            dynamic_programming::list_subset(&set, set.len(), r, 0, &mut data, 0),
        );
        data.same(&v);
    }
    println!("}}\ntest \"rho rotation\" {{");
    let mut state: State = core::array::from_fn(|x| {
        core::array::from_fn(|y| core::array::from_fn(|z| (x * 31 + y * 17 + z * z) % 7 < 3))
    });
    println!("    let state: [[[bool; 64]; 5]; 5] = {state:?}\n    rho(mut state)");
    rho(&mut state);
    for (x, plane) in state.iter().enumerate() {
        for (y, lane) in plane.iter().enumerate() {
            for (z, bit) in lane.iter().enumerate() {
                bit.same(&format!("state[{x}][{y}][{z}]"));
            }
        }
    }
    println!("}}\ntest \"numeric helpers\" {{");
    use conversions::MetricLengthUnit::*;
    macro_rules! lengths { ($($from:ident $to:ident),*) => { $(for x in [1.5f64, -0.0, 1e300, f64::NAN] {
        check(
            &format!("convert_metric_length({}, .{}, .{})", bits(x), stringify!($from), stringify!($to)),
            conversions::convert_metric_length(x, $from, $to),
        );
    })* } }
    lengths!(Meter Kilometer, Kilometer Meter, Yottameter Meter, Meter Yottameter, Petameter Gigameter, Terameter Terameter);
    for (cost, salvage, total, periods) in [
        (10000.0, 1000.0, 5000.0, vec![1000.0, 2500.0, 1500.0]),
        (500.0, 0.0, 3.0, vec![1.0, 1.0]),
        (500.0, 600.0, 3.0, vec![1.0]),
        (500.0, 1.0, 0.0, vec![1.0]),
        (500.0, 1.0, 5.0, vec![]),
        (500.0, 1.0, 5.0, vec![9.0]),
    ] {
        fallible(
            &format!(
                "units_of_production_depreciation({cost:?}, {salvage:?}, {total:?}, {periods:?})"
            ),
            financial::units_of_production_depreciation(cost, salvage, total, &periods),
        );
    }
    println!("}}\ntest \"clusters\" {{");
    let points: Vec<Vec<f64>> = vec![
        vec![-1.1, 0.5],
        vec![-1.3, 0.25],
        vec![1.5, 9.0],
        vec![1.25, 8.0],
        vec![0.1, 4.0],
    ];
    let small: Vec<Vec<f32>> = points
        .iter()
        .map(|p| p.iter().map(|&x| x as f32).collect())
        .collect();
    for k in 1..4 {
        let v = given(&points);
        check(
            &format!("kmeans(move {v}, {k})"),
            general::kmeans_f64(points.clone(), k),
        );
        let v = given(&small);
        check(
            &format!("kmeans_2(move {v}, {k})"),
            general::kmeans_f32(small.clone(), k),
        );
    }
    let spots = [(0.0, 0.0), (3.0, 4.0), (-1.5, 2.25), (1e200, -1e200)];
    let text = |(x, y): (f64, f64)| format!("Point {{ x: {}, y: {} }}", bits(x), bits(y));
    for (case, a) in spots.into_iter().enumerate() {
        println!("}}\ntest \"points {case}\" {{");
        for b in spots {
            let [p, q] = [a, b].map(|(x, y)| geometry::Point::new(x, y));
            check(
                &format!(
                    "geometry__point__Point_euclidean_distance({}, {})",
                    text(a),
                    text(b)
                ),
                p.euclidean_distance(&q),
            );
            for c in spots {
                let r = geometry::Point::new(c.0, c.1);
                let all = format!("({}, {}, {})", text(a), text(b), text(c));
                check(
                    &format!("geometry__point__Point_consecutive_orientation{all}"),
                    p.consecutive_orientation(&q, &r),
                );
                check(
                    &format!("perpendicular_distance{all}"),
                    perpendicular_distance(&p, &q, &r),
                );
            }
        }
    }
    println!("}}\ntest \"losses and optimizer\" {{");
    for (a, b) in [
        (vec![1.0, 2.0, 8.5], vec![1.25, 5.0, 8.5]),
        (vec![], vec![]),
        (vec![1.0], vec![]),
    ] {
        for delta in [0.5, 1.0, 10.0] {
            optional(
                &format!("huber_loss({a:?}, {b:?}, {delta:?})"),
                machine_learning::huber_loss(&a, &b, delta),
            );
        }
        let (v, w) = (given(&a), given(&b));
        check(
            &format!("euclidean_distance_2({v}, {w})"),
            math::euclidean_distance(&a, &b),
        );
    }
    for (case, decay) in [None, Some(0.02)].into_iter().enumerate() {
        let mut adam = machine_learning::Adam::new(Some(0.05), None, None, decay, 2);
        let decay = decay.map_or(".None".into(), |x| format!(".Some({x:?})"));
        println!(
            "    let adam{case} = machine_learning__optimization__adam__Adam_new(.Some(0.05), .None, .None, {decay}, 2)"
        );
        let mut params = vec![1.0, -2.0];
        for gradients in [[0.1, -4.0], [0.0, 2.5], [-3.0, 1e-9]] {
            let next = adam.step(&gradients, &params);
            check(
                &format!(
                    "machine_learning__optimization__adam__Adam_step(mut adam{case}, {gradients:?}, {params:?})"
                ),
                next.clone(),
            );
            params = next;
        }
    }
    println!("}}\ntest \"decimal rounding\" {{");
    for x in [
        0.0f64,
        -0.0,
        0.5,
        -1.25,
        2.345,
        1e10,
        f64::INFINITY,
        f64::NAN,
    ] {
        check(&format!("tanh({})", bits(x)), tanh(x));
        for places in [-1, 0, 2, 5] {
            check(
                &format!("round_to_decimals({}, {places})", bits(x)),
                round_to_decimals(x, places),
            );
            check(
                &format!("round_up_to_decimal({}, {places})", bits(x)),
                round_up_to_decimal(x, places),
            );
        }
    }
    println!("}}");
}

fn bits(x: f64) -> String {
    format!("f64.from_bits({})", x.to_bits())
}

pub fn image() {
    println!("test \"shortened text and ranges\" {{");
    for text in ["", "abc", "héllo wörld", "日本語テキスト"] {
        for len in [0, 1, 3, 7, 20] {
            check(
                &format!("limit_string_len({text:?}, {len})"),
                limit_string_len(text, len),
            );
        }
    }
    for (x, y) in [((0, 0), (0, 0)), ((3, 9), (2, 4)), ((0, u32::MAX), (7, 8))] {
        let rect = image::math::Rect::from_xy_ranges(x.0..x.1, y.0..y.1);
        let v = name();
        println!("    let {v} = math__rect__Rect_from_xy_ranges({x:?}, {y:?})");
        for (field, value) in [
            ("x", rect.x),
            ("y", rect.y),
            ("width", rect.width),
            ("height", rect.height),
        ] {
            value.same(&format!("{v}.{field}"));
        }
    }
    println!("}}\ntest \"cloned images\" {{");
    for (variant, pixel, channels) in [
        ("Luma", "Luma", 1),
        ("LumaA", "LumaA", 2),
        ("Rgb", "Rgb", 3),
        ("Rgba", "Rgba", 4),
    ] {
        for ty in ["u8", "u16"] {
            let v = name();
            let data: Vec<usize> = (1..=channels * 2).collect();
            println!(
                "    let {v} = DynamicImage.Image{variant}{} {{ field0: ImageBuffer<{pixel}<{ty}>, Vec<{ty}>> {{ width: 2, height: 1, _phantom: (), color: CicpRgb {{ primaries: .SRgb, transfer: .SRgb, luminance: .NonConstant }}, data: {data:?} }} }}",
                &ty[1..]
            );
            println!("    let copy{v} = images__dynimage__DynamicImage_clone({v})");
            println!(
                "    assert match copy{v} {{ .Image{variant}{} {{ field0 }} => field0.width == 2 && field0.height == 1 && field0.data == {data:?}, _ => false }}",
                &ty[1..]
            );
        }
    }
    println!("}}");
}

pub fn imageproc() {
    println!("test \"composed projections and gradients\" {{");
    for sigma in [0.5f32, 1.0, 12.75] {
        let v = name();
        println!("    let {v} = filter__bilateral__GaussianEuclideanColorDistance_new({sigma:?})");
        sigma.powi(2).same(&format!("{v}.sigma_squared"));
    }
    for (dx, dy) in [
        (0.0f32, 0.0f32),
        (3.0, -4.0),
        (0.6, 0.7),
        (1e6, 1.0),
        (f32::NAN, 1.0),
    ] {
        let [a, b] = [dx, dy].map(|x| format!("f32.from_bits({})", x.to_bits()));
        check(
            &format!("gradient_magnitude({a}, {b})"),
            gradient_magnitude(dx, dy),
        );
    }
    let class = |k| match k {
        0 => TransformationClass::Translation,
        1 => TransformationClass::Affine,
        _ => TransformationClass::Projection,
    };
    let label = |c: &TransformationClass| match c {
        TransformationClass::Translation => "Translation",
        TransformationClass::Affine => "Affine",
        TransformationClass::Projection => "Projection",
    };
    let cells =
        |k: usize| core::array::from_fn::<f32, 9, _>(|n| ((n * 7 + k * 5) % 11) as f32 * 0.3 - 1.4);
    let make = |k: usize| Matrix {
        transform: cells(k),
        inverse: cells(k + 1),
        class: class(k % 3),
    };
    let text = |k: usize| {
        let m = make(k);
        format!(
            "Projection {{ transform: {:?}, inverse: {:?}, class: .{} }}",
            m.transform,
            m.inverse,
            label(&m.class)
        )
    };
    for i in 0..3 {
        for j in 3..6 {
            for (call, p) in [
                (
                    "geometric_transformations__Projection_and_then",
                    make(j) * make(i),
                ),
                (
                    "_geometric_transformations__Projection_mul",
                    make(i) * make(j),
                ),
            ] {
                let v = name();
                println!("    let {v} = {call}({}, {})", text(i), text(j));
                println!("    assert {v}.class is .{}", label(&p.class));
                for n in 0..9 {
                    p.transform[n].same(&format!("{v}.transform[{n}]"));
                    p.inverse[n].same(&format!("{v}.inverse[{n}]"));
                }
            }
        }
        for (x, y) in [(0.0f32, 1.0f32), (13.25, -4.5), (1e30, 1e30)] {
            let v = name();
            let (a, b) = make(i) * (x, y);
            println!(
                "    let {v}: (f32, f32) = _geometric_transformations__Projection_mul_2({}, ({x:?}, {y:?}))",
                text(i)
            );
            a.same(&format!("{v}.0"));
            b.same(&format!("{v}.1"));
        }
    }
    println!("}}");
}

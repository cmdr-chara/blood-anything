//! Runtime comparisons for optional equality, owned rows and text windows.
use serde_json::{Number, Value, json};
use std::hint::black_box;

#[allow(dead_code)]
mod original {
    use std::f64::consts::E;
    include!("text_helpers.rs");
}
use original::*;

fn value(value: &Value) -> String {
    match value {
        Value::Null => "Value.Null".into(),
        Value::Bool(b) => format!("Value.Bool {{ field0: {b} }}"),
        Value::String(s) => format!("Value.String {{ field0: {s:?} }}"),
        Value::Array(_) => "Value.Array { field0: [] }".into(),
        Value::Object(_) => unreachable!(),
        Value::Number(n) => {
            let n = match (n.as_u64(), n.as_i64(), n.as_f64()) {
                (Some(n), _, _) => format!("PosInt {{ field0: {n} }}"),
                (_, Some(i64::MIN), _) => "NegInt { field0: -9223372036854775807 - 1 }".into(),
                (_, Some(n), _) => format!("NegInt {{ field0: {n} }}"),
                (_, _, Some(n)) => format!("Float {{ field0: {n:?} }}"),
                _ => unreachable!(),
            };
            format!("Value.Number {{ field0: Number {{ n: N.{n} }} }}")
        }
    }
}

pub fn json() {
    let values = [
        json!(null),
        json!(true),
        json!(false),
        json!("7"),
        json!([]),
        json!(0),
        json!(7),
        json!(-7),
        json!(255),
        json!(i64::MIN),
        json!(i64::MAX),
        json!(u64::MAX),
        Value::Number(Number::from_f64(7.0).unwrap()),
        Value::Number(Number::from_f64(-0.0).unwrap()),
    ];
    println!("test \"json values equal scalars\" {{");
    for (case, v) in values.iter().enumerate() {
        println!("    let value{case}: Value = {}", value(v));
        macro_rules! check {
            ($($ty:ident $own:literal $borrowed:literal),*) => {$(
                for n in [$ty::MIN, $ty::MAX, 0, 7, (0 as $ty).wrapping_sub(7)] {
                    let text = if n as i128 == i64::MIN as i128 { "(-9223372036854775807 - 1)".into() } else { format!("({n})") };
                    let mut owned = v.clone();
                    println!("    assert value__Value_eq_{}(value{case}, {text}) == {}", $own, *v == n);
                    println!("    assert {}_eq({text}, value{case}) == {}", stringify!($ty), n == *v);
                    println!("    assert __a_value__Value_eq{}(value{case}, {text}) == {}", $borrowed, black_box(v) == n);
                    println!("    assert __a_mut_value__Value_eq{}(value{case}, {text}) == {}", $borrowed, &mut owned == n);
                }
            )*};
        }
        check!(i8 4 "", i16 5 "_2", i32 6 "_3", i64 7 "_4", isize 8 "_5",
            u8 9 "_6", u16 10 "_7", u32 11 "_8", u64 12 "_9", usize 13 "_10");
        println!(
            "    assert eq_i64(value{case}, -7) == {} && eq_u64(value{case}, 255) == {}",
            *v == -7i64,
            *v == 255u64
        );
        for b in [false, true] {
            println!("    assert eq_bool(value{case}, {b}) == {}", *v == b);
        }
        if case % 4 == 3 {
            println!("}}\ntest \"json values equal scalars {case}\" {{");
        }
    }
    println!("}}");
}

fn rows(name: &str, rows: &[Vec<i32>]) {
    println!("    assert {name}.len() == {}", rows.len());
    for (i, row) in rows.iter().enumerate() {
        println!("    assert {name}[{i}].len() == {}", row.len());
        for (j, value) in row.iter().enumerate() {
            println!("    assert {name}[{i}][{j}] == {value}");
        }
    }
}

pub fn algorithms() {
    println!("test \"matrix minors and cofactors\" {{");
    let matrices = [
        vec![vec![-4]],
        vec![vec![3, 8], vec![-2, 5]],
        vec![vec![6, 24, 1], vec![13, 16, 10], vec![20, 17, 15]],
        vec![
            vec![1, 0, 2, -1],
            vec![3, 0, 0, 5],
            vec![2, 1, 4, -3],
            vec![1, 0, 5, 0],
        ],
    ];
    for (case, matrix) in matrices.iter().enumerate() {
        println!("    let matrix{case}: Vec<Vec<i32>> = {matrix:?}");
        println!(
            "    assert ciphers__hill_cipher__HillCipher_determinant(matrix{case}) == {}",
            HillCipher::determinant(matrix)
        );
        for (row, col) in [(0, 0), (1, 0), (0, 2), (9, 9)] {
            println!(
                "    let minor{case}_{row}{col}: Vec<Vec<i32>> = ciphers__hill_cipher__HillCipher_get_minor(matrix{case}, {row}, {col})"
            );
            rows(
                &format!("minor{case}_{row}{col}"),
                &HillCipher::get_minor(matrix, row, col),
            );
        }
        if matrix.len() > 1 {
            println!(
                "    let cofactors{case}: Vec<Vec<i32>> = ciphers__hill_cipher__HillCipher_cofactor_matrix(matrix{case})"
            );
            rows(
                &format!("cofactors{case}"),
                &HillCipher::cofactor_matrix(matrix),
            );
        }
    }
    println!("}}\ntest \"LZ77 tokens\" {{");
    let mut case = 0;
    for (window, ahead) in [(13, 6), (4, 1), (2, 1), (40, 3)] {
        for text in [
            "",
            "a",
            "aaaaaa",
            "ababcbababaa",
            "abcabcabcabcd",
            "perché però perché",
            "\u{1d11e}x\u{1d11e}x\u{1d11e}",
        ] {
            let compressor = LZ77Compressor::new(window, ahead);
            let tokens = compressor.compress(text);
            println!(
                "    let pack{case}: LZ77Compressor = compression__lz77__LZ77Compressor_new({window}, {ahead})"
            );
            println!(
                "    let tokens{case}: Vec<Token> = compression__lz77__LZ77Compressor_compress(pack{case}, {text:?})\n    assert tokens{case}.len() == {}",
                tokens.len()
            );
            for (i, token) in tokens.iter().enumerate() {
                println!(
                    "    assert tokens{case}[{i}].offset == {} && tokens{case}[{i}].length == {} && tokens{case}[{i}].indicator == {}",
                    token.offset, token.length, token.indicator as u32
                );
            }
            if !text.is_empty() {
                let token = compressor.find_encoding_token(text, "abab\u{e9}");
                println!(
                    "    let token{case}: Token = compression__lz77__LZ77Compressor_find_encoding_token(pack{case}, {text:?}, \"abab\u{e9}\")\n    assert token{case}.offset == {} && token{case}.length == {} && token{case}.indicator == {}",
                    token.offset, token.length, token.indicator as u32
                );
            }
            case += 1;
        }
    }
    println!("}}\ntest \"centroids, gradients and board positions\" {{");
    macro_rules! centroids {
        ($ty:ident $module:ident $suffix:literal) => {
            let points: Vec<Vec<$ty>> = vec![vec![1.0, 2.5], vec![-3.0, 0.1], vec![7.25, 9.0], vec![0.3, -4.0]];
            for (case, (labels, k)) in [(vec![0, 1, 0, 1], 2), (vec![2, 2, 1, 0], 3), (vec![0, 0, 0, 0], 1)].iter().enumerate() {
                let result = kmeans::$module::recompute_centroids(&points, labels, *k);
                println!("    let points{0}{case}: Vec<Vec<{0}>> = {points:?}\n    let labels{0}{case}: Vec<u64> = {labels:?}\n    let means{0}{case}: Vec<Vec<{0}>> = recompute_centroids{1}(points{0}{case}, labels{0}{case}, {k})", stringify!($ty), $suffix);
                for (i, row) in result.iter().enumerate() {
                    for (j, x) in row.iter().enumerate() {
                        println!("    assert means{}{case}[{i}][{j}].to_bits() == {}", stringify!($ty), x.to_bits());
                    }
                }
            }
        };
    }
    centroids!(f64 f64 "");
    centroids!(f32 f32 "_2");
    let data = vec![
        (vec![0.5, -1.0], 1.0),
        (vec![2.0, 3.0], 0.0),
        (vec![-4.0, 0.25], 1.0),
    ];
    for (case, params) in [[0.0, 0.0, 0.0], [0.1, -0.7, 1.3], [-2.0, 0.5, 0.01]]
        .iter()
        .enumerate()
    {
        let result = derivative(params, &data);
        println!(
            "    let params{case}: Vec<f64> = {params:?}\n    let data{case}: Vec<(Vec<f64>, f64)> = {data:?}\n    let slope{case}: Vec<f64> = derivative(params{case}, data{case})\n    assert slope{case}.len() == {}",
            result.len()
        );
        for (i, x) in result.iter().enumerate() {
            println!("    assert slope{case}[{i}].to_bits() == {}", x.to_bits());
        }
    }
    use Players::*;
    for (case, board) in [
        vec![vec![Blank; 3]; 3],
        vec![vec![PlayerX, Blank], vec![], vec![Blank, PlayerO, Blank]],
        vec![],
    ]
    .iter()
    .enumerate()
    {
        let text = board
            .iter()
            .map(|row| {
                format!(
                    "[{}]",
                    row.iter()
                        .map(|p| format!("Players.{p:?}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let result = available_positions(board);
        println!(
            "    let board{case}: Vec<Vec<Players>> = [{text}]\n    let free{case}: Vec<Position> = available_positions(board{case})\n    assert free{case}.len() == {}",
            result.len()
        );
        for (i, p) in result.iter().enumerate() {
            println!(
                "    assert free{case}[{i}].x == {} && free{case}[{i}].y == {}",
                p.x, p.y
            );
        }
    }
    for (case, (values, item)) in [
        (vec![3i64, 5, 5, -1], 5),
        (vec![], 1),
        (vec![2], 9),
        (vec![4, 8], 8),
    ]
    .into_iter()
    .enumerate()
    {
        let found = the_algorithms_rust::searching::linear_search(&item, &values);
        println!(
            "    let hay{case}: Vec<i64> = {values:?}\n    let item{case}: i64 = {item}\n    assert linear_search(item{case}, hay{case}) == {}",
            found.map_or("Option<u64>.None".into(), |i| format!(
                "Option<u64>.Some({i})"
            ))
        );
    }
    println!("}}");
}

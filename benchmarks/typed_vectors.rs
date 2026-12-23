// The helper script adds the private algorithms from the pinned Rust checkout.
use the_algorithms_rust::{
    conversions::{PressureUnit, WeightUnit},
    general::HuffmanEncoding,
    graph::LowestCommonAncestorOnline,
    math::{pascal_triangle, sum_of_harmonic_progression},
};

fn vector<T: std::fmt::Debug>(name: &str, values: &[T]) {
    println!("    assert {name}.len() == {}", values.len());
    for (i, value) in values.iter().enumerate() {
        println!("    assert {name}[{i}] == {value:?}");
    }
}

fn constructors() {
    println!("test \"Supported units and empty encodings\" {{");
    for (name, units) in [
        ("pressure__PressureUnit", PressureUnit::supported_units()),
        ("weight__WeightUnit", WeightUnit::supported_units()),
    ] {
        println!("    let {name} = conversions__{name}_supported_units()");
        vector(name, &units);
    }
    for (name, encoding) in [
        ("new", HuffmanEncoding::new()),
        ("default", HuffmanEncoding::default()),
    ] {
        println!("    let h_{name} = general__huffman_encoding__HuffmanEncoding_{name}()");
        println!("    assert h_{name}.num_bits == {}", encoding.num_bits);
        vector(&format!("h_{name}.data"), &encoding.data);
    }
    println!("}}");
    for n in [0, 1, 3, 12] {
        let tree = LowestCommonAncestorOnline::new(n);
        let triangle = pascal_triangle(n as i32);
        println!("test \"Vector rows {n}\" {{");
        println!(
            "    let tree = graph__lowest_common_ancestor__LowestCommonAncestorOnline_new({n})"
        );
        vector("tree.height", &tree.height);
        println!(
            "    assert tree.parents_sparse_table.len() == {}",
            tree.parents_sparse_table.len()
        );
        for (i, row) in tree.parents_sparse_table.iter().enumerate() {
            vector(&format!("tree.parents_sparse_table[{i}]"), row);
        }
        println!("    let rows = pascal_triangle({n})");
        println!("    assert rows.len() == {}", triangle.len());
        for (i, row) in triangle.iter().enumerate() {
            vector(&format!("rows[{i}]"), row);
        }
        println!("}}");
    }
}

fn patterns() {
    for (i, (s, pattern)) in [
        ("", "x"),
        ("abcd", "z"),
        ("aaaa", "aa"),
        ("abababa", "aba"),
        ("éaééa", "éa"),
        ("abcdababc", "ababc"),
        ("𝕊", "𝕊"),
    ]
    .into_iter()
    .enumerate()
    {
        let text: Vec<_> = s.chars().collect();
        let needle: Vec<_> = pattern.chars().collect();
        let table = build_partial_match_table(&needle);
        let expected = find_pattern(&text, &needle, &table);
        let codes = |chars: Vec<char>| chars.into_iter().map(u32::from).collect::<Vec<_>>();
        println!("test \"Pattern {i}\" {{");
        println!("    let text: Vec<u32> = {:?}", codes(text));
        println!("    let needle: Vec<u32> = {:?}", codes(needle));
        println!("    let table: Vec<u64> = {table:?}");
        println!("    let actual = find_pattern(text, needle, table)");
        vector("actual", &expected);
        println!("}}");
    }
}

pub fn compare() {
    constructors();
    patterns();
    println!("test \"Harmonic series\" {{");
    for (first, delta, count) in [
        (1.0, 1.0, 1),
        (3.0, 0.5, 4),
        (0.25, 2.0, 12),
        (-1.0, -2.0, 4),
    ] {
        let bits = sum_of_harmonic_progression(first, delta, count).to_bits();
        println!(
            "    assert sum_of_harmonic_progression({first:?}, {delta:?}, {count}).to_bits() == {bits}"
        );
    }
    println!("}}");
    for (index, pivot) in [0.0, 1.0, -2.0, 3.5].into_iter().enumerate() {
        let mut matrix = vec![vec![pivot, 5.0, 11.0], vec![3.0, 7.0, -2.5]];
        println!("test \"Echelon {index}\" {{");
        println!("    let matrix: Vec<Vec<f32>> = {matrix:?}");
        echelon(&mut matrix, 0, 0);
        println!("    echelon(mut matrix, 0, 0)");
        for (j, row) in matrix.iter().enumerate() {
            for (k, value) in row.iter().enumerate() {
                println!(
                    "    assert matrix[{j}][{k}].to_bits() == {}",
                    value.to_bits()
                );
            }
        }
        println!("}}");
    }
}

// The helper script adds the private algorithms from the pinned Rust checkout.
use std::cmp::{max, min};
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
        println!("    let table = build_partial_match_table(needle)");
        vector("table", &table);
        println!("    let actual = find_pattern(text, needle, table)");
        vector("actual", &expected);
        let offsets = the_algorithms_rust::string::knuth_morris_pratt(s, pattern);
        println!("    let offsets = knuth_morris_pratt({s:?}, {pattern:?})");
        vector("offsets", &offsets);
        let rolling = the_algorithms_rust::string::rabin_karp(s, pattern);
        println!("    let rolling = rabin_karp({s:?}, {pattern:?})");
        vector("rolling", &rolling);
        println!("}}");
    }
}

fn skipped_values() {
    println!("test \"Generic three-way minimum\" {{");
    for (a, b, c) in [(1, 4, 3), (7, -2, 3), (7, 0, -9), (2, 2, 2)] {
        let expected = _min3(a, b, c);
        println!("    assert _min3<i32>({a}, {b}, {c}) == {expected}");
    }
    println!("}}");
    for (i, values) in [
        vec![],
        vec![42],
        vec![-4, -1, -8],
        vec![4, -5, 2, 3, -6, 4],
        vec![0, 7, 0, 7, -1],
    ]
    .into_iter()
    .enumerate()
    {
        let mut low = values.first().copied().unwrap_or(0);
        let mut high = low;
        println!("test \"Skip first {i}\" {{");
        println!("    let values: Vec<i32> = {values:?}");
        println!("    let low: i32 = {low}\n    let high: i32 = {high}");
        max_min(&values, &mut low, &mut high);
        println!("    max_min(values, mut low, mut high)");
        println!("    assert low == {low} && high == {high}");
        let mut sorted = values.clone();
        the_algorithms_rust::sorting::bingo_sort(&mut sorted);
        println!("    let sorted: Vec<i32> = {values:?}");
        println!("    bingo_sort(mut sorted)");
        vector("sorted", &sorted);
        let best = the_algorithms_rust::general::max_sub_array(values);
        println!("    assert max_sub_array(move values) == {best}");
        println!("}}");
    }
}

fn copies() {
    for (i, (sub, children)) in [("", vec![]), ("a", vec![1]), ("é𝕊", vec![1, 4, 1])]
        .into_iter()
        .enumerate()
    {
        println!("test \"Suffix node {i}\" {{");
        println!("    let children: Vec<u64> = {children:?}");
        println!("    let node = string__suffix_tree__Node_new({sub:?}, move children)");
        let node = Node::new(sub.into(), children);
        println!("    assert node.sub == {:?}", node.sub);
        vector("node.ch", &node.ch);
        println!("}}");
    }
    for (i, (s, w, a, b)) in [
        ("", "", 0, 0),
        ("a", "", 0, 0),
        ("b", "a", 0, 0),
        ("aaaaab", "a", 0, 0),
        ("xé𝕊é𝕊", "yé𝕊", 1, 1),
    ]
    .into_iter()
    .enumerate()
    {
        let text: Vec<_> = s.chars().collect();
        let window: Vec<_> = w.chars().collect();
        let len = LZ77Compressor::match_length_from_index(&text, &window, a, b);
        let codes = |chars: Vec<char>| chars.into_iter().map(u32::from).collect::<Vec<_>>();
        println!("test \"LZ77 window {i}\" {{");
        println!("    let text: Vec<u32> = {:?}", codes(text));
        println!("    let window: Vec<u32> = {:?}", codes(window));
        println!(
            "    assert compression__lz77__LZ77Compressor_match_length_from_index(text, window, {a}, {b}) == {len}"
        );
        println!("}}");
    }
    for n in 0..=3 {
        let matrix: Vec<_> = (0..n * n).map(|i| i as f64 - 1.25).collect();
        let eigen: Vec<_> = (0..n).map(|i| i as f64 + 0.5).collect();
        let actual = deflate_matrix(&matrix, &eigen, 1.5, n);
        println!("test \"Deflate matrix {n}\" {{");
        println!("    let matrix: Vec<f64> = {matrix:?}");
        println!("    let eigen: Vec<f64> = {eigen:?}");
        println!("    let result = deflate_matrix(matrix, eigen, 1.5, {n})");
        println!("    assert result.len() == {}", actual.len());
        for (j, value) in actual.iter().enumerate() {
            println!("    assert result[{j}].to_bits() == {}", value.to_bits());
            println!(
                "    assert matrix[{j}].to_bits() == {}",
                matrix[j].to_bits()
            );
        }
        println!("}}");
    }
}

fn cycles() {
    let graph = "backtracking__hamiltonian_cycle__Graph";
    for (i, (matrix, start)) in [
        (vec![], 0),
        (vec![vec![true, false]], 0),
        (vec![vec![true]], 1),
        (vec![vec![false]], 0),
        (vec![vec![true]], 0),
        (vec![vec![false, true], vec![false, false]], 0),
        (vec![vec![false, true], vec![true, false]], 1),
        (
            vec![
                vec![false, true, true],
                vec![true, false, false],
                vec![false, true, false],
            ],
            0,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        println!("test \"Hamiltonian cycle {i}\" {{");
        println!("    let matrix: Vec<Vec<bool>> = {matrix:?}");
        let expected =
            the_algorithms_rust::backtracking::find_hamiltonian_cycle(matrix.clone(), start);
        println!("    match (try find_hamiltonian_cycle(move matrix, {start})) {{");
        match expected {
            Ok(Some(path)) => {
                println!("        .Ok(.Some(path)) => {{");
                vector("path", &path);
                println!("        }},");
            }
            Ok(None) => println!("        .Ok(.None) => {{}},"),
            Err(error) => println!(
                "        .Err(e) => {{ match e.value {{ .{error:?} => {{}}, _ => {{ assert false }} }} }},"
            ),
        }
        println!("        _ => {{ assert false }}\n    }}");
        if let Ok(g) = Graph::new(matrix)
            && start < g.num_vertices()
        {
            println!(
                "    let g = Graph {{ adjacency_matrix: {:?} }}",
                g.adjacency_matrix
            );
            let mut path = vec![None; g.num_vertices()];
            let mut visited = vec![false; g.num_vertices()];
            path[0] = Some(start);
            visited[start] = true;
            println!("    let visited: Vec<bool> = {visited:?}");
            println!(
                "    let path: Vec<Option<u64>> = [{}]",
                path.iter()
                    .map(|v| format!("Option<u64>.{v:?}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            for v in 0..g.num_vertices() {
                let safe = g.is_safe(v, &visited, &path, 1);
                println!("    assert {graph}_is_safe(g, {v}, visited, path, 1) == {safe}");
            }
            let found = g.hamiltonian_cycle_util(&mut path, &mut visited, 1);
            println!(
                "    assert {graph}_hamiltonian_cycle_util(g, mut path, mut visited, 1) == {found}"
            );
            vector("visited", &visited);
            for (j, step) in path.iter().enumerate() {
                if let Some(vertex) = step {
                    println!("    assert path[{j}].unwrap_or(999) == {vertex}");
                } else {
                    println!("    assert path[{j}].is_none()");
                }
            }
        }
        println!("}}");
    }
}

// Compare bytes so control characters and interpolation markers never enter
// the generated string literals.
fn check_text(expr: &str, expected: &str) {
    println!("    let output = {expr}");
    println!("    assert output.len() == {}", expected.len());
    for (i, byte) in expected.bytes().enumerate() {
        println!("    assert std.text.byte(output, {i}) == {byte}");
    }
}

fn string_edits() {
    use the_algorithms_rust::{
        ciphers::{base64_decode, base64_encode, gronsfeld_decrypt, gronsfeld_encrypt},
        compression::move_to_front_decode,
        conversions::{decimal_to_binary, decimal_to_hexadecimal, hexadecimal_to_binary},
        math::get_week_day,
    };
    println!("test \"Collect mapped characters\" {{");
    println!("    let digits: [u8; 3] = [3, 0, 9]");
    for text in ["", "a", "ZzAa", "ab-cd ef!", "水é", "Åa水x𐍈Y"] {
        check_text(
            &format!("process({text:?}, digits, true)"),
            &gronsfeld_encrypt(text, "309").unwrap(),
        );
        check_text(
            &format!("process({text:?}, digits, false)"),
            &gronsfeld_decrypt(text, "309").unwrap(),
        );
    }
    println!("}}");
    println!("test \"Weekday names\" {{");
    for day in 1..=7 {
        println!(
            "    assert get_week_day(2024, 1, {day}) == {:?}",
            get_week_day(2024, 1, day)
        );
    }
    println!("}}");
    println!("test \"Hexadecimal bit strings\" {{");
    for input in ["", "0123456789", "abcdef", "ABCDEF", "00bF", "Fz", "水"] {
        super::assert_result(
            &format!("hexadecimal_to_binary({input:?})"),
            hexadecimal_to_binary(input).map(|bits| format!("{bits:?}")),
        );
    }
    println!("}}");
    println!("test \"Decode run lengths by Unicode scalar\" {{");
    for input in ["", "  ", "123", "0a1b", "3a2é5中", "2𝄞1e3́", "0004Z", "1 1a", "12𝄞"] {
        let decoded = the_algorithms_rust::string::run_length_decoding(input);
        check_text(&format!("run_length_decoding({input:?})"), &decoded);
    }
    println!("}}");
    println!("test \"Binary digits from a local character iterator\" {{");
    for n in [0, 1, 2, 13, 255, 1 << 63, u64::MAX] {
        println!("    assert decimal_to_binary({n}u64) == {:?}", decimal_to_binary(n));
    }
    println!("}}");
    println!("test \"Invalid Base64 byte and padding errors\" {{");
    for input in ["A", "Zm8", "Z!", "水", "abcé"] {
        let (message, byte) = base64_decode(input).unwrap_err();
        println!("    match (try base64_decode({input:?})) {{");
        println!("        .Err(e) => {{ assert e.value.0 == {message:?}; assert e.value.1 == {byte} }},");
        println!("        _ => {{ assert false }}\n    }}");
    }
    println!("}}");
    for (i, bytes) in [
        vec![],
        vec![0],
        vec![255],
        vec![1, 2],
        vec![3, 4, 5],
        vec![255, 0, 255, 0],
        "é水".as_bytes().to_vec(),
        (0..=255).collect(),
    ]
    .into_iter()
    .enumerate()
    {
        println!("test \"Decoding positions {i}\" {{");
        println!("    let data: Vec<u8> = {bytes:?}");
        check_text("move_to_front_decode(data)", &move_to_front_decode(&bytes));
        println!("}}");
        println!("test \"Encoding bytes {i}\" {{");
        println!("    let data: Vec<u8> = {bytes:?}");
        let encoded = base64_encode(&bytes);
        let decoded = base64_decode(&encoded).unwrap();
        println!("    assert base64_encode(data) == {encoded:?}");
        println!("    let expected: Vec<u8> = {decoded:?}");
        println!("    match (try base64_decode({encoded:?})) {{");
        println!("        .Ok(actual) => {{ assert actual == expected }},");
        println!("        _ => {{ assert false }}\n    }}");
        println!("}}");
    }
    for n in [0, 1, 3, 84, 85, 86, 7224, 7225, 7226, u32::MAX] {
        println!("test \"Base85 digits {n}\" {{");
        check_text(&format!("base10_to_85({n})"), &base10_to_85(n));
        println!("}}");
    }
    for n in [0, 1, 9, 10, 15, 16, 255, 256, 1 << 63, u64::MAX] {
        println!("test \"Hex digits {n}\" {{");
        println!(
            "    assert decimal_to_hexadecimal({n}) == {:?}",
            decimal_to_hexadecimal(n)
        );
        println!("}}");
    }
    for (i, (s, n)) in [("", 0), ("", 3), ("12", 1), ("12", 2), ("12", 6), ("é", 4)]
        .into_iter()
        .enumerate()
    {
        println!("test \"Left padding {i}\" {{");
        println!("    let input: str = {s:?}");
        println!(
            "    assert normalize(move input, {n}) == {:?}",
            normalize(s.into(), n)
        );
        println!("}}");
    }
}

fn vector_edits() {
    use the_algorithms_rust::{compression::move_to_front_encode, math::amicable_pairs_under_n};
    for (i, text) in [
        "",
        "aaaa",
        "banana",
        "abracadabra",
        "ÿéAÿ",
        "水abc水",
        "abcabcabc",
    ]
    .into_iter()
    .enumerate()
    {
        println!("test \"Move to front {i}\" {{");
        println!("    let encoded = move_to_front_encode({text:?})");
        vector("encoded", &move_to_front_encode(text));
        println!("}}");
    }
    for n in [0, 1, 6, 219, 220, 284, 285, 1211, 1300] {
        println!("test \"Amicable numbers below {n}\" {{");
        if let Some(pairs) = amicable_pairs_under_n(n) {
            println!("    match amicable_pairs_under_n({n}) {{");
            println!("    .Some(pairs) => {{");
            println!("        assert pairs.len() == {}", pairs.len());
            for (i, (a, b)) in pairs.iter().enumerate() {
                println!("        assert pairs[{i}].0 == {a} && pairs[{i}].1 == {b}");
            }
            println!("    }}, .None => {{ assert false }} }}");
        } else {
            println!("    assert amicable_pairs_under_n({n}).is_none()");
        }
        println!("}}");
    }
}

fn primes() {
    use the_algorithms_rust::math::{prime_check, prime_numbers};
    println!("test \"Primality\" {{");
    for n in 0..=255 {
        println!("    assert prime_check({n}) == {}", prime_check(n));
    }
    println!("}}");
    for n in [0, 1, 2, 3, 4, 9, 16, 25, 31, 64, 97, 128] {
        println!("test \"Primes through {n}\" {{");
        println!("    let primes = prime_numbers({n})");
        vector("primes", &prime_numbers(n));
        if n >= 2 {
            let mut sieve = vec![true; n + 1];
            sieve[..2].fill(false);
            let mut result = vec![];
            let end = (n as f64).sqrt() as usize;
            println!("    let sieve: Vec<bool> = {sieve:?}");
            println!("    let result: Vec<u64> = []");
            println!("    update_sieve(mut sieve, {end}, {n}, mut result)");
            update_sieve(&mut sieve, end, n, &mut result);
            vector("sieve", &sieve);
            vector("result", &result);
        }
        println!("}}");
    }
}

fn subslices() {
    use the_algorithms_rust::math::{gcd, lcm};
    use the_algorithms_rust::number_theory::compute_totient;
    for (i, values) in [
        &[0][..],
        &[7],
        &[0, 5],
        &[14, 21],
        &[8, 12, 24],
        &[1, 2, 3, 4, 5],
        &[9, 9, 9, 9],
    ]
    .iter()
    .enumerate()
    {
        println!("test \"Recursive divisors {i}\" {{");
        println!("    let numbers: Vec<u64> = {values:?}");
        println!("    assert gcd_4(numbers) == {}", gcd(values));
        println!("    assert lcm(numbers) == {}", lcm(values));
        println!("}}");
    }
    for n in [0, 1, 2, 3, 4, 5, 9, 16, 25, 97, 128] {
        println!("test \"Totients through {n}\" {{");
        println!("    let values = compute_totient({n})");
        vector("values", &compute_totient(n));
        println!("}}");
    }
}

fn compression() {
    use the_algorithms_rust::compression::{LZ77Compressor, Token, run_length_encode};
    for (i, text) in ["", "a", "aaa", "ababa", "aaabbbbbc", "111100000", "a bb cc"]
        .iter()
        .enumerate()
    {
        let expected = run_length_encode(text);
        println!("test \"Run lengths {i}\" {{");
        println!("    let runs = run_length_encode({text:?})");
        println!("    assert runs.len() == {}", expected.len());
        for (j, (ch, count)) in expected.into_iter().enumerate() {
            println!(
                "    assert runs[{j}].0 == {} && runs[{j}].1 == {count}",
                ch as u32
            );
        }
        println!("}}");
    }
    let decoder = LZ77Compressor::new(13, 6);
    for (i, tokens) in [
        vec![],
        vec![Token::new(0, 0, '水')],
        vec![Token::new(0, 0, 'a'), Token::new(1, 8, 'z')],
        vec![
            Token::new(0, 0, 'a'),
            Token::new(0, 0, 'b'),
            Token::new(2, 5, 'é'),
        ],
        decoder.compress("ababcbababaa"),
    ]
    .iter()
    .enumerate()
    {
        let entries: Vec<_> = tokens
            .iter()
            .map(|t| {
                format!(
                    "Token {{ offset: {}, length: {}, indicator: {} }}",
                    t.offset, t.length, t.indicator as u32
                )
            })
            .collect();
        println!("test \"LZ77 decompression {i}\" {{");
        println!("    let decoder = LZ77Compressor {{ search_buffer_size: 7 }}");
        println!("    let tokens: Vec<Token> = [{}]", entries.join(", "));
        check_text(
            "compression__lz77__LZ77Compressor_decompress(decoder, tokens)",
            &decoder.decompress(tokens),
        );
        println!("}}");
    }
}

fn geometry() {
    use the_algorithms_rust::math::perfect_square_binary_search;

    println!("test \"Perfect squares by binary search\" {{");
    for n in [-19, 0, 1, 2, 3, 4, 80, 81, 82, 90_000, 92_681] {
        println!(
            "    assert perfect_square_binary_search({n}) == {}",
            perfect_square_binary_search(n)
        );
    }
    println!("}}");

    println!("test \"Polygon area in either winding order\" {{");
    for coordinates in [
        vec![],
        vec![(1.0, 2.0)],
        vec![(0.0, 0.0), (1.0, 1.0), (2.0, 2.0)],
        vec![(-1.5, 0.0), (0.0, 1.0), (2.0, 0.0)],
        vec![(0.0, 0.0), (0.0, 2.0), (3.0, 2.0), (3.0, 0.0)],
    ] {
        let mut points: Vec<Point> = coordinates.into_iter().map(|(x, y)| Point { x, y }).collect();
        for _ in 0..2 {
            println!("    let points: Vec<Point_2> = []");
            for Point { x, y } in &points {
                println!("    points.push(Point_2 {{ x: {x:?}, y: {y:?} }})");
            }
            println!("    assert area_of_polygon(points).to_bits() == {}u64", area_of_polygon(&points).to_bits());
            points.reverse();
        }
    }
    println!("}}");
}

fn ipv4_addresses() {
    use the_algorithms_rust::conversions::{Ipv4Error, alt_ipv4_to_decimal, ipv4_to_decimal};

    println!("test \"IPv4 octets and parse errors\" {{");
    for address in [
        "", "1.2.3", "1.2.3.4.5", ".1.2.3", "1..2.3", "1.2.3.",
        "0.0.0.0", "255.255.255.255", "127.0.0.1", "001.+2.003.4",
        "0.0.0.256", "4294967295.2.3.4", "4294967296.2.3.4",
        "é.2.3.4", "-1.2.3.4", "1. 2.3.4", "256.x.1.2", "x.256.1.2",
    ] {
        for (name, result) in [
            ("ipv4_to_decimal", ipv4_to_decimal(address)),
            ("alt_ipv4_to_decimal", alt_ipv4_to_decimal(address)),
        ] {
            let arm = match result {
                Ok(value) => format!(".Ok(n) => n == {value}u32"),
                Err(Ipv4Error::InvalidOctet(value)) => format!(
                    ".Err(e) => match e.value {{ .InvalidOctet {{ field0: n }} => n == {value}u32, _ => false }}"
                ),
                Err(error) => format!(".Err(e) => e.value is .{error:?}"),
            };
            println!("    assert match (try {name}({address:?})) {{ {arm}, _ => false }}");
        }
    }
    println!("}}");
}

pub fn compare() {
    ipv4_addresses();
    geometry();
    println!("test \"LZ77 search buffers\" {{");
    let prefix = "compression__lz77__LZ77Compressor_";
    let custom = LZ77Compressor::new(21, 4);
    let default = LZ77Compressor::default();
    println!(
        "    assert {prefix}new(21, 4).search_buffer_size == {}",
        custom.search_buffer_size
    );
    println!(
        "    assert {prefix}default().search_buffer_size == {}",
        default.search_buffer_size
    );
    println!("}}");
    subslices();
    compression();
    for (i, text) in ["a", "aba", "abc", "ababaca", "aaaa", "é水é", "aéa水"]
        .iter()
        .enumerate()
    {
        let original: Vec<_> = text.chars().collect();
        let reversed: Vec<_> = original.iter().copied().rev().collect();
        let suffix = compute_suffix(&original);
        let expected = compute_prefix_match(&original, &reversed, &suffix);
        println!("test \"Palindrome prefix {i}\" {{");
        let codes = |v: &[char]| v.iter().map(|&ch| u32::from(ch)).collect::<Vec<_>>();
        println!("    let a: Vec<u32> = {:?}", codes(&original));
        println!("    let b: Vec<u32> = {:?}", codes(&reversed));
        println!("    let s: Vec<u64> = {suffix:?}");
        println!("    let result = compute_prefix_match(a, b, s)");
        vector("result", &expected);
        println!("}}");
    }
    string_edits();
    vector_edits();
    primes();
    let cipher = HillCipher {
        encrypt_key: vec![],
        break_key: 0,
    };
    println!("test \"Hill alphabet positions\" {{");
    println!("    let cipher = HillCipher {{ encrypt_key: [], break_key: 0 }}");
    for n in -1..=37 {
        let code = cipher.replace_digit(n) as u32;
        println!(
            "    assert ciphers__hill_cipher__HillCipher_replace_digit(cipher, {n}) == {code}"
        );
    }
    for ch in KEY_STRING.chars().chain(['a', '!', '水', '🦀']) {
        let expected = cipher.replace_letter(ch).unwrap_or(99);
        println!(
            "    assert ciphers__hill_cipher__HillCipher_replace_letter(cipher, {}).unwrap_or(99) == {expected}",
            ch as u32
        );
    }
    println!("}}");
    cycles();
    skipped_values();
    copies();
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
        check_matrix(&matrix);
        eliminate(&mut matrix, 1);
        println!("    eliminate(mut matrix, 1)");
        check_matrix(&matrix);
        println!("}}");
    }
}

fn check_matrix(matrix: &[Vec<f32>]) {
    for (j, row) in matrix.iter().enumerate() {
        for (k, value) in row.iter().enumerate() {
            println!(
                "    assert matrix[{j}][{k}].to_bits() == {}",
                value.to_bits()
            );
        }
    }
}

"""Compare Huffman codes and decoded text with the original Rust map order."""

import json
from pathlib import Path
import tempfile
import unittest

from test_branch_insert import native
from test_hash_local_order import compare
from test_quicksort3_rand_range import blood_test
from test_recursive_branch_argument import CHECKOUT
from test_typed import installed

SOURCE = CHECKOUT / "src/compression/huffman_encoding.rs"

EXCLUDED = """
pub fn changed(mut rows: HashMap<char, usize>) -> BinaryHeap<usize> {
    rows.insert('q', 10);
    rows.into_iter().map(|(_, v)| v).collect()
}
pub fn local(text: &str) -> BinaryHeap<usize> {
    let rows = build_frequency_map(text);
    rows.into_iter().map(|(_, v)| v).collect()
}
pub fn borrowed(rows: &mut HashMap<char, String>) -> usize {
    let result: HashMap<&str, char> = rows.iter().map(|(k, v)| (v.as_str(), *k)).collect();
    result.len()
}
pub fn escaping(rows: &HashMap<char, String>) -> usize {
    let result: HashMap<&str, &char> = rows.iter().map(|(k, v)| (v.as_str(), k)).collect();
    result.len()
}
pub fn custom(rows: HashMap<char, usize, std::hash::BuildHasherDefault<std::hash::DefaultHasher>>) -> BinaryHeap<usize> {
    rows.into_iter().map(|(_, v)| v).collect()
}
"""

DRIVER = """
fn order<V>(table: &HashMap<char, V>) {
    println!("{:?}", table.keys().map(|k| *k as u32).collect::<Vec<_>>());
}

fn main() {
    for text in ["", "aaaa", "ab", "ab", "abcdefg", "aaabbc", "abracadabra", "🌍世界🌍a"] {
        if text.is_empty() { println!("[]"); }
        let (encoded, codes) = huffman_encode(text);
        let decoded = huffman_decode(&encoded, &codes);
        assert_eq!(decoded, text);
        order(&codes);
        println!("{text:?}");
        println!("{encoded:?}");
        println!("{:?}", codes.values().collect::<Vec<_>>());
    }
    // Duplicate code strings make the last visited entry observable.
    let codes = HashMap::from([('a', "0".into()), ('b', "0".into()), ('c', "11".into())]);
    order(&codes);
    println!("{:?}", huffman_decode("01101", &codes));
}
"""


def vector(order):
    return "[" + ", ".join(f"{key}u32" for key in order) + "]"


@unittest.skipUnless(installed() and SOURCE.is_file(), "requires Blood and pinned TheAlgorithms")
class HuffmanCompression(unittest.TestCase):
    def test_hash_order(self):
        source = SOURCE.read_text()
        # Only the Rust oracle records the order of the actual frequency map.
        oracle = source.replace("fn main()", "fn demo()").replace(
            "let tree = build_huffman_tree", "order(&frequencies); let tree = build_huffman_tree",
        )
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, functions, rows = compare(root, source + EXCLUDED, oracle + DRIVER)
            for name in ("build_huffman_tree", "huffman_encode", "huffman_decode"):
                self.assertIsNone(functions[name]["todo"], functions[name])
                self.assertEqual(functions[name]["needs"], ["BaMapOrder_u32"])
            for name in ("changed", "local", "borrowed", "escaping"):
                self.assertEqual(functions[name]["todo"], "hash iteration order", name)
            self.assertIsNotNone(functions["custom"]["todo"])

            cases = []
            for i in range(0, len(rows) - 2, 5):
                frequency_order, code_order, text, encoded, codes = rows[i:i+5]
                expected = json.dumps(text, ensure_ascii=False)
                checks = [f'assert output.1.lookup({k}u32) == .Some("{v}")'
                          for k, v in zip(code_order, codes)]
                cases.append(f"""
layer InputOrder{i}: BaMapOrder_u32 {{
    fn snapshot(parameter: u64, members: [u32]) -> Vec<u32> {{
        assert members.len() == {len(codes)}u64
        if parameter == 0u64 {{ {vector(frequency_order)} }} else {{
            assert parameter == 1u64
            {vector(code_order)}
        }}
    }}
}}
test "Rust Huffman code table and roundtrip {i}" {{
    provide {{ InputOrder{i} }} {{
        let output = huffman_encode({expected})
        assert output.0 == "{encoded}"
        assert output.1.len() == {len(codes)}u64
        {chr(10).join(checks)}
        assert huffman_decode(output.0, output.1) == {expected}
    }}
}}""")
            order, decoded = rows[-2:]
            # Insert the duplicate keys in the opposite order so reading
            # Blood's own dense view silently would always give a wrong answer.
            first, last = [key for key in order if key != ord("c")]
            cases.append(f"""
layer DuplicateOrder: BaMapOrder_u32 {{
    fn snapshot(parameter: u64, members: [u32]) -> Vec<u32> {{
        assert parameter == 1u64 && members.len() == 3u64
        {vector(order)}
    }}
}}
test "duplicate inverse keys and incomplete last code" {{
    let codes = Map.new<u32, str>()
    codes.insert({last}u32, "0")
    codes.insert({first}u32, "0")
    codes.insert(99u32, "11")
    provide {{ DuplicateOrder }} {{
        assert huffman_decode("01101", codes) == "{decoded}"
    }}
}}""")
            native(root, port, cases)

            bad = ["namespace baport"]
            for i, order in enumerate(([97], [97, 97], [97, 99])):
                bad.append(f"""
layer Invalid{i}: BaMapOrder_u32 {{
    fn snapshot(parameter: u64, members: [u32]) -> Vec<u32> {{ {vector(order)} }}
}}
test "reject invalid visit order {i}" {{
    provide {{ Invalid{i} }} {{ let output = huffman_encode("ab") }}
}}""")
            (port / "bad_test.blood").write_text("\n".join(bad))
            run = blood_test(port, root / "bad", "bad_test.blood")
            self.assertIn("executed=3 passed=0 failed=3 skipped=0 refused=0", run.stdout + run.stderr)
            self.assertIn("blood trap:", run.stdout + run.stderr)

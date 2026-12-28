import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
CLI = ["python3", str(REPO / "skills" / "blood-anything" / "scripts" / "ba.py"), "translate"]


def blood_env():
    env = dict(os.environ)
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    return env


def installed():
    return shutil.which("blood") is not None


HUFFMAN_RS = 'use std::{\n    cmp::Ordering,\n    collections::{BTreeMap, BinaryHeap},\n};\n\n#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]\npub struct HuffmanValue {\n    // For the `value` to overflow, the sum of frequencies should be bigger\n    // than u64. So we should be safe here\n    /// The encoded value\n    pub value: u64,\n    /// number of bits used (up to 64)\n    pub bits: u32,\n}\n\npub struct HuffmanNode<T> {\n    pub left: Option<Box<HuffmanNode<T>>>,\n    pub right: Option<Box<HuffmanNode<T>>>,\n    pub symbol: Option<T>,\n    pub frequency: u64,\n}\n\nimpl<T> PartialEq for HuffmanNode<T> {\n    fn eq(&self, other: &Self) -> bool {\n        self.frequency == other.frequency\n    }\n}\n\nimpl<T> PartialOrd for HuffmanNode<T> {\n    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {\n        Some(self.cmp(other))\n    }\n}\n\nimpl<T> Eq for HuffmanNode<T> {}\n\nimpl<T> Ord for HuffmanNode<T> {\n    fn cmp(&self, other: &Self) -> Ordering {\n        self.frequency.cmp(&other.frequency).reverse()\n    }\n}\n\nimpl<T: Clone + Copy + Ord> HuffmanNode<T> {\n    /// Turn the tree into the map that can be used in encoding\n    pub fn get_alphabet(\n        height: u32,\n        path: u64,\n        node: &HuffmanNode<T>,\n        map: &mut BTreeMap<T, HuffmanValue>,\n    ) {\n        match node.symbol {\n            Some(s) => {\n                map.insert(\n                    s,\n                    HuffmanValue {\n                        value: path,\n                        bits: height,\n                    },\n                );\n            }\n            None => {\n                Self::get_alphabet(height + 1, path, node.left.as_ref().unwrap(), map);\n                Self::get_alphabet(\n                    height + 1,\n                    path | (1 << height),\n                    node.right.as_ref().unwrap(),\n                    map,\n                );\n            }\n        }\n    }\n}\n\npub struct HuffmanDictionary<T> {\n    pub alphabet: BTreeMap<T, HuffmanValue>,\n    pub root: HuffmanNode<T>,\n}\n\nimpl<T: Clone + Copy + Ord> HuffmanDictionary<T> {\n    /// Creates a new Huffman dictionary from alphabet symbols and their frequencies.\n    ///\n    /// Returns `None` if the alphabet is empty.\n    ///\n    /// # Arguments\n    /// * `alphabet` - A slice of tuples containing symbols and their frequencies\n    ///\n    /// # Example\n    /// ```\n    /// # use the_algorithms_rust::general::HuffmanDictionary;\n    /// let freq = vec![(\'a\', 5), (\'b\', 2), (\'c\', 1)];\n    /// let dict = HuffmanDictionary::new(&freq).unwrap();\n    ///\n    pub fn new(alphabet: &[(T, u64)]) -> Option<Self> {\n        if alphabet.is_empty() {\n            return None;\n        }\n\n        let mut alph: BTreeMap<T, HuffmanValue> = BTreeMap::new();\n\n        // Special case: single symbol\n        if alphabet.len() == 1 {\n            let (symbol, _freq) = alphabet[0];\n            alph.insert(\n                symbol,\n                HuffmanValue {\n                    value: 0,\n                    bits: 1, // Must use at least 1 bit per symbol\n                },\n            );\n\n            let root = HuffmanNode {\n                left: None,\n                right: None,\n                symbol: Some(symbol),\n                frequency: alphabet[0].1,\n            };\n\n            return Some(HuffmanDictionary {\n                alphabet: alph,\n                root,\n            });\n        }\n\n        let mut queue: BinaryHeap<HuffmanNode<T>> = BinaryHeap::new();\n        for (symbol, freq) in alphabet.iter() {\n            queue.push(HuffmanNode {\n                left: None,\n                right: None,\n                symbol: Some(*symbol),\n                frequency: *freq,\n            });\n        }\n        for _ in 1..alphabet.len() {\n            let left = queue.pop().unwrap();\n            let right = queue.pop().unwrap();\n            let sm_freq = left.frequency + right.frequency;\n            queue.push(HuffmanNode {\n                left: Some(Box::new(left)),\n                right: Some(Box::new(right)),\n                symbol: None,\n                frequency: sm_freq,\n            });\n        }\n        if let Some(root) = queue.pop() {\n            HuffmanNode::get_alphabet(0, 0, &root, &mut alph);\n            Some(HuffmanDictionary {\n                alphabet: alph,\n                root,\n            })\n        } else {\n            None\n        }\n    }\n    pub fn encode(&self, data: &[T]) -> HuffmanEncoding {\n        let mut result = HuffmanEncoding::new();\n        for value in data.iter() {\n            result.add_data(self.alphabet[value]);\n        }\n        result\n    }\n}\npub struct HuffmanEncoding {\n    pub num_bits: u64,\n    pub data: Vec<u64>,\n}\n\nimpl Default for HuffmanEncoding {\n    fn default() -> Self {\n        Self::new()\n    }\n}\n\nimpl HuffmanEncoding {\n    pub fn new() -> Self {\n        HuffmanEncoding {\n            num_bits: 0,\n            data: vec![0],\n        }\n    }\n    #[inline]\n    pub fn add_data(&mut self, data: HuffmanValue) {\n        let shift = (self.num_bits & 63) as u32;\n        let val = data.value;\n        *self.data.last_mut().unwrap() |= val.wrapping_shl(shift);\n        if (shift + data.bits) >= 64 {\n            self.data.push(val.wrapping_shr(64 - shift));\n        }\n        self.num_bits += data.bits as u64;\n    }\n\n    #[inline]\n    fn get_bit(&self, pos: u64) -> bool {\n        (self.data[(pos >> 6) as usize] & (1 << (pos & 63))) != 0\n    }\n\n    /// In case the encoding is invalid, `None` is returned\n    pub fn decode<T: Clone + Copy + Ord>(&self, dict: &HuffmanDictionary<T>) -> Option<Vec<T>> {\n        // Handle empty encoding\n        if self.num_bits == 0 {\n            return Some(vec![]);\n        }\n\n        // Special case: single symbol in dictionary\n        if dict.alphabet.len() == 1 {\n            //all bits represent the same symbol\n            let symbol = dict.alphabet.keys().next()?;\n            let result = vec![*symbol; self.num_bits as usize];\n            return Some(result);\n        }\n\n        // Normal case: multiple symbols\n        let mut state = &dict.root;\n        let mut result: Vec<T> = vec![];\n\n        for i in 0..self.num_bits {\n            if let Some(symbol) = state.symbol {\n                result.push(symbol);\n                state = &dict.root;\n            }\n            state = if self.get_bit(i) {\n                state.right.as_ref()?\n            } else {\n                state.left.as_ref()?\n            }\n        }\n\n        // Check if we ended on a symbol\n        if self.num_bits > 0 {\n            result.push(state.symbol?);\n        }\n\n        Some(result)\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    fn get_frequency(bytes: &[u8]) -> Vec<(u8, u64)> {\n        let mut cnts: Vec<u64> = vec![0; 256];\n        for &b in bytes.iter() {\n            cnts[b as usize] += 1;\n        }\n        let mut result = vec![];\n        cnts.iter()\n            .enumerate()\n            .filter(|(_, &v)| v > 0)\n            .for_each(|(b, &cnt)| result.push((b as u8, cnt)));\n        result\n    }\n\n    #[test]\n    fn empty_text() {\n        let text = "";\n        let bytes = text.as_bytes();\n        let freq = get_frequency(bytes);\n        let dict = HuffmanDictionary::new(&freq);\n        assert!(dict.is_none());\n    }\n\n    #[test]\n    fn one_symbol_text() {\n        let text = "aaaa";\n        let bytes = text.as_bytes();\n        let freq = get_frequency(bytes);\n        let dict = HuffmanDictionary::new(&freq).unwrap();\n        let encoded = dict.encode(bytes);\n        assert_eq!(encoded.num_bits, 4);\n        let decoded = encoded.decode(&dict).unwrap();\n        assert_eq!(decoded, bytes);\n    }\n\n    #[test]\n    fn test_decode_empty_encoding_struct() {\n        // Create a minimal but VALID HuffmanDictionary.\n        // This is required because decode() expects a dictionary, even though\n        // the content of the dictionary doesn\'t matter when num_bits == 0.\n        let freq = vec![(b\'a\', 1)];\n        let dict = HuffmanDictionary::new(&freq).unwrap();\n\n        // Manually create the target state: an encoding with 0 bits.\n        let empty_encoding = HuffmanEncoding {\n            data: vec![],\n            num_bits: 0,\n        };\n\n        let result = empty_encoding.decode(&dict);\n\n        assert_eq!(result, Some(vec![]));\n    }\n\n    #[test]\n    fn minimal_decode_end_check() {\n        let freq = vec![(b\'a\', 1), (b\'b\', 1)];\n        let bytes = b"ab";\n\n        let dict = HuffmanDictionary::new(&freq).unwrap();\n        let encoded = dict.encode(bytes);\n\n        // This decode will go through the main loop and hit the final \'if self.num_bits > 0\' check.\n        let decoded = encoded.decode(&dict).unwrap();\n\n        assert_eq!(decoded, bytes);\n    }\n\n    #[test]\n    fn test_decode_corrupted_stream_dead_end() {\n        // Create a dictionary with three symbols to ensure a deeper tree.\n        // This makes hitting a dead-end (None pointer) easier.\n        let freq = vec![(b\'a\', 1), (b\'b\', 1), (b\'c\', 1)];\n        let bytes = b"ab";\n        let dict = HuffmanDictionary::new(&freq).unwrap();\n\n        let encoded = dict.encode(bytes);\n\n        // Manually corrupt the stream to stop mid-symbol.\n        // We will truncate num_bits by a small amount (e.g., 1 bit).\n        // This forces the loop to stop on an *intermediate* node.\n        let corrupted_encoding = HuffmanEncoding {\n            data: encoded.data,\n            // Shorten the bit count by one. The total length of the \'ab\' stream\n            // is likely 4 or 5 bits. This forces the loop to end one bit early,\n            // leaving the state on an internal node.\n            num_bits: encoded\n                .num_bits\n                .checked_sub(1)\n                .expect("Encoding should be > 0 bits"),\n        };\n\n        // Assert that the decode fails gracefully.\n        // The loop finishes, the final \'if self.num_bits > 0\' executes,\n        // and result.push(state.symbol?) fails because state.symbol is None.\n        assert_eq!(corrupted_encoding.decode(&dict), None);\n    }\n\n    #[test]\n    fn small_text() {\n        let text = "Hello world";\n        let bytes = text.as_bytes();\n        let freq = get_frequency(bytes);\n        let dict = HuffmanDictionary::new(&freq).unwrap();\n        let encoded = dict.encode(bytes);\n        assert_eq!(encoded.num_bits, 32);\n        let decoded = encoded.decode(&dict).unwrap();\n        assert_eq!(decoded, bytes);\n    }\n    #[test]\n    fn lorem_ipsum() {\n        let text = concat!(\n            "The quick brown fox jumped over the lazy dog.",\n            "Lorem ipsum dolor sit amet, consectetur ",\n            "adipiscing elit, sed do eiusmod tempor incididunt ut labore et ",\n            "dolore magna aliqua. Facilisis magna etiam tempor orci. Nullam ",\n            "non nisi est sit amet facilisis magna. Commodo nulla facilisi ",\n            "nullam vehicula. Interdum posuere lorem ipsum dolor. Elit eget ",\n            "gravida cum sociis natoque penatibus. Dictum sit amet justo donec ",\n            "enim. Tempor commodo ullamcorper a lacus vestibulum sed. Nisl ",\n            "suscipit adipiscing bibendum est ultricies. Sit amet aliquam id ",\n            "diam maecenas ultricies."\n        );\n        let bytes = text.as_bytes();\n        let freq = get_frequency(bytes);\n        let dict = HuffmanDictionary::new(&freq).unwrap();\n        let encoded = dict.encode(bytes);\n        assert_eq!(encoded.num_bits, 2372);\n        let decoded = encoded.decode(&dict).unwrap();\n        assert_eq!(decoded, bytes);\n\n        let text = "The dictionary should work on other texts too";\n        let bytes = text.as_bytes();\n        let encoded = dict.encode(bytes);\n        assert_eq!(encoded.num_bits, 215);\n        let decoded = encoded.decode(&dict).unwrap();\n        assert_eq!(decoded, bytes);\n    }\n}\n'

CALLERS_RS = 'use huffman_encoding::{HuffmanEncoding, HuffmanDictionary};\n\nfn encode_str(dict: &HuffmanDictionary<u8>, s: &[u8]) -> HuffmanEncoding {\n    let mut bits = HuffmanEncoding::new();\n    for b in s {\n        let hv = dict.alphabet[b];\n        bits.add_data(hv);\n    }\n    bits\n}\n\nfn dict_ab() -> HuffmanDictionary<u8> {\n    HuffmanDictionary::new(&[(b\'a\', 5), (b\'b\', 2), (b\'c\', 1)]).unwrap()\n}\n\npub fn roundtrip_valid() -> u64 {\n    let dict = dict_ab();\n    let bits = encode_str(&dict, b"abca");\n    match bits.decode(&dict) {\n        Some(v) => v.iter().fold(0u64, |acc, x| acc * 256 + *x as u64),\n        None => 99999,\n    }\n}\n\npub fn decode_empty() -> u64 {\n    let dict = dict_ab();\n    let bits = HuffmanEncoding::new();\n    match bits.decode(&dict) {\n        Some(v) => 5000 + v.len() as u64,\n        None => 99999,\n    }\n}\n\npub fn decode_single_symbol_alphabet() -> u64 {\n    let dict = HuffmanDictionary::new(&[(b\'z\', 3)]).unwrap();\n    let bits = encode_str(&dict, b"zzzz");\n    match bits.decode(&dict) {\n        Some(v) => v.iter().fold(0u64, |acc, x| acc * 256 + *x as u64) + v.len() as u64,\n        None => 99999,\n    }\n}\n\npub fn decode_truncated() -> u64 {\n    let dict = dict_ab();\n    let full = encode_str(&dict, b"ab");\n    let mut short = HuffmanEncoding::new();\n    short.num_bits = 1;\n    short.data = full.data.clone();\n    match short.decode(&dict) {\n        Some(v) => 7000 + v.len() as u64,\n        None => 8888,\n    }\n}\n\npub fn decode_repeated() -> u64 {\n    let dict = HuffmanDictionary::new(&[(b\'a\', 9), (b\'b\', 1)]).unwrap();\n    let bits = encode_str(&dict, b"aaaaab");\n    match bits.decode(&dict) {\n        Some(v) => v.iter().fold(1u64, |acc, x| acc * 256 + *x as u64),\n        None => 99999,\n    }\n}\n\npub fn decode_invalid_none() -> u64 {\n    // \'c\' is the deepest symbol; a stream ending right after its first\n    // edge bits leaves the cursor at a node without a symbol -> None.\n    let dict = dict_ab();\n    let full = encode_str(&dict, b"c");\n    let mut short = HuffmanEncoding::new();\n    let cbits = dict.alphabet[&b\'c\'].bits as u64;\n    short.num_bits = cbits - 1;\n    short.data = full.data.clone();\n    match short.decode(&dict) {\n        Some(v) => 6000 + v.len() as u64,\n        None => 4444,\n    }\n}\n\npub fn decode_panic_free_empty_dict() -> u64 {\n    // HuffmanDictionary::new with empty alphabet must be None, not panic.\n    match HuffmanDictionary::<u8>::new(&[]) {\n        Some(_) => 1111,\n        None => 2222,\n    }\n}\n\npub fn direct_generic_oracle() -> u64 {\n    // Mirror of the blood direct-generic test: single-symbol dictionary,\n    // manually built encoding with num_bits = 4.\n    let dict = HuffmanDictionary::new(&[(b\'z\', 3)]).unwrap();\n    let mut enc = HuffmanEncoding::new();\n    enc.num_bits = 4;\n    enc.data = vec![0u64];\n    match enc.decode(&dict) {\n        Some(v) => v.iter().fold(7u64, |acc, x| acc * 256 + *x as u64),\n        None => 99999,\n    }\n}'

ORACLE_BIN = (
    "fn main() {\n"
    '    println!("v {}", huffprobe::roundtrip_valid());\n'
    '    println!("e {}", huffprobe::decode_empty());\n'
    '    println!("s {}", huffprobe::decode_single_symbol_alphabet());\n'
    '    println!("t {}", huffprobe::decode_truncated());\n'
    '    println!("r {}", huffprobe::decode_repeated());\n'
    '    println!("i {}", huffprobe::decode_invalid_none());\n'
    '    println!("d {}", huffprobe::decode_panic_free_empty_dict());\n'
    '    println!("g {}", huffprobe::direct_generic_oracle());\n'
    "}\n"
)


def build_probe(tmp):
    main = tmp / "probe"
    (main / "src" / "bin").mkdir(parents=True)
    (main / "Cargo.toml").write_text(
        '[package]\nname = "huffprobe"\nversion = "0.1.0"\nedition = "2021"\n'
    )
    (main / "src" / "lib.rs").write_text(
        "pub mod huffman_encoding;\n" + CALLERS_RS
    )
    (main / "src" / "huffman_encoding.rs").write_text(HUFFMAN_RS)
    (main / "src" / "bin" / "oracle.rs").write_text(ORACLE_BIN)
    run = subprocess.run(
        ["cargo", "run", "--quiet", "--bin", "oracle"],
        cwd=main, capture_output=True, text=True, timeout=240,
    )
    rows = dict(
        line.split() for line in run.stdout.strip().splitlines() if line.strip()
    )
    assert len(rows) == 8, f"oracle failed: {run.stderr[-500:]}"
    return main, rows


@unittest.skipUnless(installed(), "blood missing")
class HuffmanDecode(unittest.TestCase):
    def test_decode_matches_rust(self):
        tmp = Path(tempfile.mkdtemp(prefix="ba-huffdec-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        main, rows = build_probe(tmp)
        port = tmp / "port"
        result = subprocess.run(
            [*CLI, str(main / "Cargo.toml"), str(port), "--rustc"],
            capture_output=True, text=True, env=blood_env(),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-1500:])
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        # The decode body itself must translate generically, and every caller.
        self.assertIsNone(
            items["huffman_encoding::HuffmanEncoding::decode"]["todo"]
        )
        for name in [
            "roundtrip_valid", "decode_empty", "decode_single_symbol_alphabet",
            "decode_truncated", "decode_repeated",
            "decode_invalid_none", "decode_panic_free_empty_dict",
            "direct_generic_oracle",
        ]:
            self.assertIsNone(items[name]["todo"], f"{name}: {items[name]['todo']}")
        checked = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
            cwd=port, capture_output=True, text=True, env=blood_env(),
        )
        reportc = json.loads(checked.stdout)
        self.assertEqual(reportc["diagnostics"], [], checked.stdout[-1200:])
        test = port / "decode_test.blood"
        test.write_text(
            "namespace baport\n\n"
            'test "valid roundtrip oracle" {\n'
            f"    assert roundtrip_valid() == {rows['v']}u64\n"
            "}\n\n"
            'test "empty data oracle" {\n'
            f"    assert decode_empty() == {rows['e']}u64\n"
            "}\n\n"
            'test "single symbol alphabet oracle" {\n'
            f"    assert decode_single_symbol_alphabet() == {rows['s']}u64\n"
            "}\n\n"
            'test "truncated stream oracle" {\n'
            f"    assert decode_truncated() == {rows['t']}u64\n"
            "}\n\n"
            'test "repeated symbols oracle" {\n'
            f"    assert decode_repeated() == {rows['r']}u64\n"
            "}\n\n"
            'test "invalid stream none oracle" {\n'
            f"    assert decode_invalid_none() == {rows['i']}u64\n"
            "}\n\n"
            'test "empty dictionary oracle" {\n'
            f"    assert decode_panic_free_empty_dict() == {rows['d']}u64\n"
            "}\n\n"
            'test "direct generic call oracle" {\n'
            "    let dopt: Option<HuffmanDictionary<u8>> = huffman_encoding__HuffmanDictionary_T__new<u8>([(122u8, 3u64)])\n"
            "    let dict: HuffmanDictionary<u8> = match dopt { .Some(d) => d, .None => { assert false } }\n"
            "    let enc: HuffmanEncoding = HuffmanEncoding { num_bits: 4u64, data: [0u64] }\n"
            "    let decoded: Option<Vec<u8>> = huffman_encoding__HuffmanEncoding_decode<u8>(enc, dict)\n"
            "    assert decoded == Option<Vec<u8>>.Some([122u8, 122u8, 122u8, 122u8])\n"
            "}\n"
        )
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / "native-db", test.name],
            cwd=port, capture_output=True, text=True, env=blood_env(),
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output[-2500:])
        self.assertIn(
            "picked=8 executed=8 passed=8 failed=0 skipped=0 refused=0", output
        )


if __name__ == "__main__":
    unittest.main()

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate"]
CHECKOUT = Path(os.environ.get(
    "BA_ALGORITHMS_CHECKOUT",
    Path(__file__).resolve().parents[2] / "clones" / "Rust",
))
REAL_SOURCE = CHECKOUT / "src/general/huffman_encoding.rs"


def blood_env():
    env = dict(os.environ)
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    return env


def installed():
    return shutil.which("blood") is not None


# Probe callers exercising the real module: valid roundtrip, empty data,
# single-symbol alphabet, truncated and invalid streams, repeated symbols,
# the empty-dictionary error path, and the byte-exact direct-generic oracle.
CALLERS_RS = r'''
use huffman_encoding::{HuffmanEncoding, HuffmanDictionary};

fn encode_str(dict: &HuffmanDictionary<u8>, s: &[u8]) -> HuffmanEncoding {
    let mut bits = HuffmanEncoding::new();
    for b in s {
        let hv = dict.alphabet[b];
        bits.add_data(hv);
    }
    bits
}

fn dict_ab() -> HuffmanDictionary<u8> {
    HuffmanDictionary::new(&[(b'a', 5), (b'b', 2), (b'c', 1)]).unwrap()
}

pub fn roundtrip_valid() -> u64 {
    let dict = dict_ab();
    let bits = encode_str(&dict, b"abca");
    match bits.decode(&dict) {
        Some(v) => v.iter().fold(0u64, |acc, x| acc * 256 + *x as u64),
        None => 99999,
    }
}

pub fn decode_empty() -> u64 {
    let dict = dict_ab();
    let bits = HuffmanEncoding::new();
    match bits.decode(&dict) {
        Some(v) => 5000 + v.len() as u64,
        None => 99999,
    }
}

pub fn decode_single_symbol_alphabet() -> u64 {
    let dict = HuffmanDictionary::new(&[(b'z', 3)]).unwrap();
    let bits = encode_str(&dict, b"zzzz");
    match bits.decode(&dict) {
        Some(v) => v.iter().fold(0u64, |acc, x| acc * 256 + *x as u64) + v.len() as u64,
        None => 99999,
    }
}

pub fn decode_truncated() -> u64 {
    let dict = dict_ab();
    let full = encode_str(&dict, b"ab");
    let mut short = HuffmanEncoding::new();
    short.num_bits = 1;
    short.data = full.data.clone();
    match short.decode(&dict) {
        Some(v) => 7000 + v.len() as u64,
        None => 8888,
    }
}

pub fn decode_repeated() -> u64 {
    let dict = HuffmanDictionary::new(&[(b'a', 9), (b'b', 1)]).unwrap();
    let bits = encode_str(&dict, b"aaaaab");
    match bits.decode(&dict) {
        Some(v) => v.iter().fold(1u64, |acc, x| acc * 256 + *x as u64),
        None => 99999,
    }
}

pub fn decode_invalid_none() -> u64 {
    // 'c' is the deepest symbol; a stream ending right after its first
    // edge bits leaves the cursor at a node without a symbol -> None.
    let dict = dict_ab();
    let full = encode_str(&dict, b"c");
    let mut short = HuffmanEncoding::new();
    let cbits = dict.alphabet[&b'c'].bits as u64;
    short.num_bits = cbits - 1;
    short.data = full.data.clone();
    match short.decode(&dict) {
        Some(v) => 6000 + v.len() as u64,
        None => 4444,
    }
}

pub fn decode_panic_free_empty_dict() -> u64 {
    // HuffmanDictionary::new with empty alphabet must be None, not panic.
    match HuffmanDictionary::<u8>::new(&[]) {
        Some(_) => 1111,
        None => 2222,
    }
}

pub fn direct_generic_bytes() -> Vec<u8> {
    // Mirrors the blood direct-generic test exactly: single-symbol
    // dictionary, manually built encoding with num_bits = 4.
    let dict = HuffmanDictionary::new(&[(b'z', 3)]).unwrap();
    let mut enc = HuffmanEncoding::new();
    enc.num_bits = 4;
    enc.data = vec![0u64];
    match enc.decode(&dict) {
        Some(v) => v,
        None => vec![255],
    }
}
'''

ORACLE_BIN = r'''
fn main() {
    println!("v {}", huffprobe::roundtrip_valid());
    println!("e {}", huffprobe::decode_empty());
    println!("s {}", huffprobe::decode_single_symbol_alphabet());
    println!("t {}", huffprobe::decode_truncated());
    println!("r {}", huffprobe::decode_repeated());
    println!("i {}", huffprobe::decode_invalid_none());
    println!("d {}", huffprobe::decode_panic_free_empty_dict());
    println!("g {:?}", huffprobe::direct_generic_bytes());
}
'''


def build_probe(tmp):
    main = tmp / "probe"
    (main / "src" / "bin").mkdir(parents=True)
    (main / "Cargo.toml").write_text(
        '[package]\nname = "huffprobe"\nversion = "0.1.0"\nedition = "2021"\n'
    )
    (main / "src" / "lib.rs").write_text(
        "pub mod huffman_encoding;\n" + CALLERS_RS
    )
    (main / "src" / "huffman_encoding.rs").write_text(REAL_SOURCE.read_text())
    (main / "src" / "bin" / "oracle.rs").write_text(
        "use huffprobe::*;\n" + ORACLE_BIN
    )
    run = subprocess.run(
        ["cargo", "run", "--quiet", "--bin", "oracle"],
        cwd=main, capture_output=True, text=True, timeout=240,
    )
    rows = {}
    for line in run.stdout.strip().splitlines():
        if line.strip():
            key, _, value = line.partition(" ")
            rows[key] = value
    assert len(rows) == 8, f"oracle failed: {run.stderr[-500:]}"
    return main, rows


def byte_vector(text):
    # Parse Rust's debug formatting of a Vec<u8> into blood literals.
    return ", ".join(f"{byte}u8" for byte in text.strip("[]").split(", ") if byte)


@unittest.skipUnless(installed(), "blood missing")
class HuffmanDecode(unittest.TestCase):
    def test_decode_matches_rust(self):
        self.assertTrue(REAL_SOURCE.is_file(), f"missing pinned clone at {REAL_SOURCE}")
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
        ]:
            self.assertIsNone(items[name]["todo"], f"{name}: {items[name]['todo']}")
        checked = subprocess.run(
            ["blood", "check", "--json", "--all-errors", "--db", port / "check-db"],
            cwd=port, capture_output=True, text=True, env=blood_env(),
        )
        reportc = json.loads(checked.stdout)
        self.assertEqual(reportc["diagnostics"], [], checked.stdout[-1200:])
        bytes_literal = byte_vector(rows["g"])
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
            'test "direct generic bytes oracle" {\n'
            "    let dopt: Option<HuffmanDictionary<u8>> = huffman_encoding__HuffmanDictionary_T__new<u8>([(122u8, 3u64)])\n"
            "    let dict: HuffmanDictionary<u8> = match dopt { .Some(d) => d, .None => { assert false } }\n"
            "    let enc: HuffmanEncoding = HuffmanEncoding { num_bits: 4u64, data: [0u64] }\n"
            "    let decoded: Option<Vec<u8>> = huffman_encoding__HuffmanEncoding_decode<u8>(enc, dict)\n"
            f"    assert decoded == Option<Vec<u8>>.Some([{bytes_literal}])\n"
            "}\n"
        )
        native = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port / "native-db", test.name],
            cwd=port, capture_output=True, text=True, env=blood_env(),
        )
        output = native.stdout + native.stderr
        self.assertEqual(native.returncode, 0, output[-2500:])
        self.assertIn(
            "listed=0 picked=8 executed=8 passed=8 failed=0 skipped=0 refused=0", output
        )


if __name__ == "__main__":
    unittest.main()

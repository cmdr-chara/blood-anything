import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))
REAL_SOURCE = CHECKOUT / "src/ciphers/transposition.rs"

GENERIC = r'''
use std::cmp::Ordering;

pub fn remove_mid(mut text: String) -> (char, String) {
    let ch = text.remove(1);
    (ch, text)
}
pub fn remove_unicode(mut text: String) -> (char, char, String) {
    let first = text.remove(1);
    let second = text.remove(3);
    (first, second, text)
}
pub fn remove_last_ascii(mut text: String) -> (char, String) {
    let ch = text.remove(text.len() - 1);
    (ch, text)
}
pub fn remove_effect(mut text: String, mut log: Vec<u8>) -> (char, String, Vec<u8>) {
    let at = {
        log.push(7);
        1usize
    };
    let ch = text.remove(at);
    log.push(9);
    (ch, text, log)
}
pub fn reverse_words(text: &str) -> Vec<String> {
    text.split_whitespace().rev().map(str::to_string).collect()
}
pub fn sort_ref_texts(a: String, b: String, c: String) -> Vec<String> {
    let mut indexed = vec![(1usize, &b), (0, &c), (1, &a)];
    indexed.sort();
    indexed.into_iter().map(|(_, text)| text.clone()).collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Key(pub u8);
impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
}
impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering { other.0.cmp(&self.0) }
}
pub fn sort_custom_refs(a: &Key, b: &Key) -> usize {
    let mut values = vec![(0u8, a), (0, b)];
    values.sort();
    values.len()
}
pub fn reverse_mapped(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).rev().collect()
}
'''

GENERIC_ORACLE = GENERIC + r'''
fn hex(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02x}")).collect()
}
fn hexes(values: Vec<String>) -> String {
    values.iter().map(|text| hex(text)).collect::<Vec<_>>().join(",")
}
fn main() {
    let mid = remove_mid("abcdef".to_string());
    println!("mid:{}:{}", mid.0 as u32, hex(&mid.1));
    let uni = remove_unicode("aéλ😀z".to_string());
    println!("uni:{}:{}:{}", uni.0 as u32, uni.1 as u32, hex(&uni.2));
    let last = remove_last_ascii("ab".to_string());
    println!("last:{}:{}", last.0 as u32, hex(&last.1));
    let eff = remove_effect("xyz".to_string(), vec![1u8]);
    println!("eff:{}:{}:{}:{}:{}:{}", eff.0 as u32, hex(&eff.1), eff.2[0], eff.2[1], eff.2[2], eff.2.len());
    println!("words:{}", hexes(reverse_words("alpha  beta\tgamma\u{85}delta")));
    println!("refs:{}", hexes(sort_ref_texts("middle".into(), "zoo".into(), "first".into())));
}
'''


def blood_text(hexed):
    return json.dumps(bytes.fromhex(hexed).decode(), ensure_ascii=False)


def compile_and_rows(root, source, name="oracle"):
    oracle = root / f"{name}.rs"
    oracle.write_text(source)
    binary = root / name
    built = subprocess.run(
        ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle, "-O", "-o", binary],
        capture_output=True,
        text=True,
    )
    assert built.returncode == 0, built.stdout + built.stderr
    rows = {}
    for line in subprocess.check_output([binary], text=True).splitlines():
        key, value = line.split(":", 1)
        rows[key] = value
    return rows


def blood_strings(hexes):
    return "[" + ", ".join(blood_text(part) for part in hexes.split(",")) + "]"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TranspositionEncrypt(unittest.TestCase):
    def translate(self, source, port):
        result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def check_and_native(self, root, port, test):
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "--db", str(root / (test.stem + "-check-db")), "check", "--json", "--all-errors"],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertTrue(json.loads(check.stdout)["ok"])
        self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
        native = subprocess.run(
            ["blood", "--db", str(root / (test.stem + "-test-db")), "test", "--engine", "native", test.name],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        output = native.stdout + native.stderr
        self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", output)

    def test_remove_reverse_and_reference_sort_match_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rows = compile_and_rows(root, GENERIC_ORACLE)
            source = root / "input.rs"
            source.write_text(GENERIC)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in [
                "remove_mid",
                "remove_unicode",
                "remove_last_ascii",
                "remove_effect",
                "reverse_words",
                "sort_ref_texts",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["sort_custom_refs"]["todo"], "sort of a non-scalar element")
            self.assertEqual(items["reverse_mapped"]["todo"], "rev source")

            mid_ch, mid_text = rows["mid"].split(":", 1)
            uni_first, uni_second, uni_text = rows["uni"].split(":", 2)
            last_ch, last_text = rows["last"].split(":", 1)
            eff_ch, eff_text, eff0, eff1, eff2, eff_len = rows["eff"].split(":")
            assertions = [
                f"let mid = remove_mid(\"abcdef\")",
                f"assert mid.0 == {mid_ch}u32",
                f"assert mid.1 == {blood_text(mid_text)}",
                "let uni = remove_unicode(\"aéλ😀z\")",
                f"assert uni.0 == {uni_first}u32",
                f"assert uni.1 == {uni_second}u32",
                f"assert uni.2 == {blood_text(uni_text)}",
                "let last = remove_last_ascii(\"ab\")",
                f"assert last.0 == {last_ch}u32",
                f"assert last.1 == {blood_text(last_text)}",
                "let eff = remove_effect(\"xyz\", [1u8])",
                f"assert eff.0 == {eff_ch}u32",
                f"assert eff.1 == {blood_text(eff_text)}",
                f"assert eff.2 == [{eff0}u8, {eff1}u8, {eff2}u8]",
                f"assert eff.2.len() == {eff_len}u64",
                f"assert reverse_words(\"alpha  beta\\tgamma\\u{{85}}delta\") == {blood_strings(rows['words'])}",
                f"assert sort_ref_texts(\"middle\", \"zoo\", \"first\") == {blood_strings(rows['refs'])}",
            ]
            test = port / "text_remove_test.blood"
            test.write_text("namespace baport\n\ntest \"text remove\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)

    @unittest.skipUnless(REAL_SOURCE.is_file(), "requires the TheAlgorithms checkout")
    def test_real_transposition_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            real = REAL_SOURCE.read_text()
            oracle = real + r'''
fn hex(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02x}")).collect()
}
fn main() {
    for (name, msg, order) in [
        ("single", "ABC", vec![0usize]),
        ("spread", "ABCDEFG", vec![2usize, 0, 1]),
        ("documented", "THEQUICKBROWNFOX", vec![3usize, 0, 2, 1]),
    ] {
        println!("{}:{}", name, hex(&encrypt(msg.to_string(), order.clone())));
        println!("decode_{name}:{}", hex(&decrypt(msg.to_string(), order)));
    }
}
'''
            rows = compile_and_rows(root, oracle)
            port = root / "port"
            self.translate(REAL_SOURCE, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["encrypt"]["todo"])
            self.assertIsNotNone(items["transposition"]["todo"])
            self.assertIsNone(items["decrypt"]["todo"])

            cases = [
                ("single", '"ABC"', "[0u64]"),
                ("spread", '"ABCDEFG"', "[2u64, 0u64, 1u64]"),
                ("documented", '"THEQUICKBROWNFOX"', "[3u64, 0u64, 2u64, 1u64]"),
            ]
            assertions = [
                f"assert encrypt({msg}, {order}) == {blood_text(rows[name])}"
                for name, msg, order in cases
            ]
            assertions.extend(
                f"assert decrypt({msg}, {order}) == {blood_text(rows['decode_' + name])}"
                for name, msg, order in cases
            )
            test = port / "transposition_test.blood"
            test.write_text("namespace baport\n\ntest \"transposition encrypt\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SERDE_JSON_ROOT = Path(os.environ.get("BLOOD_ANYTHING_SERDE_JSON", "/tmp/baclones/json"))
SERDE_JSON = SERDE_JSON_ROOT / "Cargo.toml"
CLI = [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", "--rustc"]

POSITIVE = r"""
pub struct Token { pub n: u64 }
pub struct Out { pub n: u64 }
impl From<Token> for Out {
    fn from(value: Token) -> Self { Out { n: value.n + 10 } }
}
pub struct Source { pub start: u64, pub end: u64 }
pub struct Stream { pub index: u64, pub end: u64 }
impl IntoIterator for Source {
    type Item = Token;
    type IntoIter = Stream;
    fn into_iter(self) -> Stream { Stream { index: self.start, end: self.end } }
}
impl Iterator for Stream {
    type Item = Token;
    fn next(&mut self) -> Option<Token> {
        if self.index >= self.end { None } else {
            let n = self.index;
            self.index += 1;
            Some(Token { n })
        }
    }
}
pub struct NumSource { pub start: u64, pub end: u64 }
pub struct NumStream { pub index: u64, pub end: u64 }
impl IntoIterator for NumSource {
    type Item = u64;
    type IntoIter = NumStream;
    fn into_iter(self) -> NumStream { NumStream { index: self.start, end: self.end } }
}
impl Iterator for NumStream {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.index >= self.end { None } else {
            let n = self.index;
            self.index += 1;
            Some(n)
        }
    }
}
pub fn collect_map<T: Into<Out>, I: IntoIterator<Item = T>>(iter: I) -> Vec<Out> {
    iter.into_iter().map(Into::into).collect()
}
pub fn collect_shifted<I: IntoIterator<Item = u64>>(iter: I, shift: u64) -> Vec<u64> {
    iter.into_iter().map(|x| x + shift).collect()
}
pub fn collect_owned<I: IntoIterator<Item = u64>>(iter: I, shift: Vec<u64>) -> Vec<u64> {
    iter.into_iter().map(move |x| x + shift[0]).collect()
}
pub fn collect_effect<I: IntoIterator<Item = u64>>(iter: I, log: &mut Vec<u64>) -> Vec<u64> {
    iter.into_iter().map(|x| {
        log.push(x);
        x + 1
    }).collect()
}
"""

NEGATIVE = r"""
pub fn projected_capture<I: IntoIterator<Item = u64>>(iter: I, pair: (Vec<u64>, u64)) -> Vec<u64> {
    iter.into_iter().map(move |x| x + pair.0[0]).collect()
}
pub fn filtered<I: IntoIterator<Item = u64>>(iter: I) -> Vec<u64> {
    iter.into_iter().map(|x| x + 1).filter(|x| x % 2 == 0).collect()
}
"""


class OpaqueIteratorCollect(unittest.TestCase):
    def translate(self, root, text):
        source = root / "input.rs"
        source.write_text(text)
        port = root / "port"
        subprocess.run([*CLI, source, port], check=True, capture_output=True)
        return port, json.loads((port / "translation.json").read_text())

    def test_lazy_map_collect_over_generic_into_iterator(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, report = self.translate(root, POSITIVE)
            items = {item["name"]: item for item in report["functions"]}
            for name in ("Out_from", "Source_into_iter", "Stream_next", "collect_map", "collect_shifted", "collect_owned", "collect_effect"):
                self.assertIsNone(items[name]["todo"], name)
            generated = (port / "port.blood").read_text()
            self.assertIn("while true", generated)
            self.assertIn("into_iter_next<I>(mut baOpaqueIterator", generated)
            self.assertIn("BaTrait_std_convert_Into.into_T(move baItem", generated)
            self.assertNotIn("for baItem", generated)

            (port / "generic_test.blood").write_text(r"""namespace baport

impl BaTrait_std_convert_Into<Out> for Token {
    fn into_T(move arg0: Token) -> Out { Out_from(move arg0) }
}
impl BaTrait_std_iter_IntoIterator<Token, Stream> for Source {
    fn into_iter(move arg0: Source) -> Stream { Source_into_iter(move arg0) }
    fn into_iter_next(mut arg0: Stream) -> Option<Token> { Stream_next(mut arg0) }
}
impl BaTrait_std_iter_IntoIterator<u64, NumStream> for NumSource {
    fn into_iter(move arg0: NumSource) -> NumStream { NumSource_into_iter(move arg0) }
    fn into_iter_next(mut arg0: NumStream) -> Option<u64> { NumStream_next(mut arg0) }
}
impl BaTrait_std_iter_IntoIterator<u64, NumStream> for NumStream {
    fn into_iter(move arg0: NumStream) -> NumStream { arg0 }
    fn into_iter_next(mut arg0: NumStream) -> Option<u64> { NumStream_next(mut arg0) }
}

test "opaque iterator collect direct generic calls" {
    let out = collect_map<Token, Stream, Source>(Source { start: 2u64, end: 5u64 })
    assert out.len() == 3
    assert out[0].n == 12u64
    assert out[1].n == 13u64
    assert out[2].n == 14u64
    let empty = collect_map<Token, Stream, Source>(Source { start: 8u64, end: 8u64 })
    assert empty.len() == 0
    let shifted = collect_shifted<NumStream, NumSource>(NumSource { start: 4u64, end: 7u64 }, 20u64)
    assert shifted.len() == 3
    assert shifted[0] == 24u64
    assert shifted[1] == 25u64
    assert shifted[2] == 26u64
    let owned = collect_owned<NumStream, NumSource>(NumSource { start: 4u64, end: 6u64 }, [30u64])
    assert owned.len() == 2
    assert owned[0] == 34u64
    assert owned[1] == 35u64
    let self_iter = collect_shifted<NumStream, NumStream>(NumStream { index: 4u64, end: 7u64 }, 20u64)
    assert self_iter.len() == 3
    assert self_iter[0] == 24u64
    assert self_iter[2] == 26u64
    let log: Vec<u64> = []
    let effects = collect_effect<NumStream, NumSource>(NumSource { start: 4u64, end: 7u64 }, mut log)
    assert effects.len() == 3
    assert effects[0] == 5u64
    assert effects[2] == 7u64
    assert log.len() == 3
    assert log[0] == 4u64
    assert log[1] == 5u64
    assert log[2] == 6u64
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "native-db"), "test", "--engine", "native", "generic_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            oracle = root / "oracle.rs"
            oracle.write_text(POSITIVE + r"""
fn main() {
    let out = collect_map::<Token, Source>(Source { start: 2, end: 5 });
    println!("{} {} {} {}", out.len(), out[0].n, out[1].n, out[2].n);
    let empty = collect_map::<Token, Source>(Source { start: 8, end: 8 });
    println!("empty {}", empty.len());
    let shifted = collect_shifted(NumSource { start: 4, end: 7 }, 20);
    println!("{} {} {}", shifted[0], shifted[1], shifted[2]);
    let owned = collect_owned(NumSource { start: 4, end: 6 }, vec![30]);
    println!("{} {}", owned[0], owned[1]);
    let self_iter = collect_shifted(NumStream { index: 4, end: 7 }, 20);
    println!("{} {}", self_iter[0], self_iter[2]);
    let mut log = Vec::new();
    let effects = collect_effect(NumSource { start: 4, end: 7 }, &mut log);
    println!("{} {} {:?}", effects[0], effects[2], log);
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(
                subprocess.check_output([binary], text=True),
                "3 12 13 14\nempty 0\n24 25 26\n34 35\n24 26\n5 7 [4, 5, 6]\n",
            )

            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors", "port.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


    @unittest.skipUnless(SERDE_JSON.exists() and shutil.which("blood"), "requires the pinned serde_json clone and Blood")
    def test_real_serde_json_value_from_iter(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port = root / "port"
            subprocess.run(
                [sys.executable, ROOT / "skills/blood-anything/scripts/ba.py", "translate", SERDE_JSON, port, "--rustc"],
                check=True,
                stdout=subprocess.DEVNULL,
            )
            report = json.loads((port / "translation.json").read_text())
            item = {item["name"]: item for item in report["functions"]}["value__Value_from_iter"]
            self.assertIsNone(item["todo"])
            generated = (port / "port.blood").read_text()
            (port / "from_iter_test.blood").write_text(r"""namespace baport

struct OpaqueTokenStream { index: u64 }
struct OpaqueTokenSource { start: u64 }

impl BaTrait_core_convert_Into<Value> for bool {
    fn into_T(move arg0: bool) -> Value { value__Value_from_13(arg0) }
}
impl BaTrait_core_iter_Iterator<bool> for OpaqueTokenStream {
    fn next(mut arg0: Self) -> Option<bool> {
        arg0.index += 1
        if arg0.index == 1 { .Some(true) } else if arg0.index == 2 { .Some(false) } else { .None }
    }
}
impl BaTrait_core_iter_IntoIterator<bool, OpaqueTokenStream> for OpaqueTokenSource {
    fn into_iter(move arg0: Self) -> OpaqueTokenStream { OpaqueTokenStream { index: arg0.start } }
    fn into_iter_next(mut arg0: OpaqueTokenStream) -> Option<bool> {
        BaTrait_core_iter_Iterator.next(mut arg0)
    }
}
test "serde Value from_iter opaque iterator" {
    let out = value__Value_from_iter<bool, OpaqueTokenStream, OpaqueTokenSource>(OpaqueTokenSource { start: 0u64 })
    assert match out {
        .Array { field0: items } => items.len() == 2 && match items[0] {
            .Bool { field0: value } => value,
            _ => false,
        } && match items[1] {
            .Bool { field0: value } => !value,
            _ => false,
        },
        _ => false,
    }
    let empty = value__Value_from_iter<bool, OpaqueTokenStream, OpaqueTokenSource>(OpaqueTokenSource { start: 2u64 })
    assert match empty { .Array { field0: items } => items.len() == 0, _ => false }
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            runtime = subprocess.run(
                ["blood", "--db", str(root / "json-db"), "test", "--engine", "native", "from_iter_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("passed=1", runtime.stdout + runtime.stderr)

            oracle_dir = root / "oracle"
            (oracle_dir / "src").mkdir(parents=True)
            (oracle_dir / "Cargo.toml").write_text(
                '[package]\nname = "oracle"\nversion = "0.0.0"\nedition = "2024"\n\n'
                '[dependencies]\nserde_json = { path = "' + str(SERDE_JSON_ROOT) + '" }\n'
            )
            (oracle_dir / "src/main.rs").write_text(r"""struct TokenSource { start: u64 }
struct TokenStream { index: u64 }
impl IntoIterator for TokenSource {
    type Item = bool;
    type IntoIter = TokenStream;
    fn into_iter(self) -> TokenStream { TokenStream { index: self.start } }
}
impl Iterator for TokenStream {
    type Item = bool;
    fn next(&mut self) -> Option<bool> {
        self.index += 1;
        match self.index {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        }
    }
}
fn main() {
    let out = serde_json::Value::from_iter(TokenSource { start: 0 });
    let serde_json::Value::Array(items) = out else { panic!("not array") };
    let first = matches!(&items[0], serde_json::Value::Bool(value) if *value);
    let second = matches!(&items[1], serde_json::Value::Bool(value) if !*value);
    let empty = serde_json::Value::from_iter(TokenSource { start: 2 });
    let serde_json::Value::Array(empty_items) = empty else { panic!("not array") };
    println!("{} {} {} {}", items.len(), first, second, empty_items.len());
}
""")
            oracle_run = subprocess.run(
                ["cargo", "run", "--quiet", "--offline", "--manifest-path", oracle_dir / "Cargo.toml"],
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.stdout, "2 true true 0\n")


    def test_borrowed_receiver_and_iterator_overrides_stay_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            text = r"""
pub struct BothStream { pub index: u64, pub end: u64 }
impl Iterator for BothStream {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.index >= self.end { None } else { self.index += 1; Some(self.index) }
    }
}
pub struct Both { pub start: u64 }
impl IntoIterator for Both {
    type Item = u64;
    type IntoIter = BothStream;
    fn into_iter(self) -> BothStream { BothStream { index: self.start, end: self.start + 1 } }
}
impl<'a> IntoIterator for &'a Both {
    type Item = u64;
    type IntoIter = BothStream;
    fn into_iter(self) -> BothStream { BothStream { index: self.start, end: self.start + 2 } }
}
pub fn collect_borrowed<'a, I>(iter: &'a I) -> Vec<u64>
where
    &'a I: IntoIterator<Item = u64>,
{
    iter.into_iter().map(|x| x + 1).collect()
}

pub struct FoldStream;
impl Iterator for FoldStream {
    type Item = u64;
    fn next(&mut self) -> Option<u64> { None }
    fn fold<B, F>(self, init: B, mut f: F) -> B
    where
        F: FnMut(B, u64) -> B,
    {
        f(init, 99)
    }
}
pub struct FoldSource;
impl IntoIterator for FoldSource {
    type Item = u64;
    type IntoIter = FoldStream;
    fn into_iter(self) -> FoldStream { FoldStream }
}

pub struct CollectStream;
impl Iterator for CollectStream {
    type Item = u64;
    fn next(&mut self) -> Option<u64> { None }
    fn collect<B: std::iter::FromIterator<u64>>(self) -> B { panic!("collect override") }
}
pub struct CollectSource;
impl IntoIterator for CollectSource {
    type Item = u64;
    type IntoIter = CollectStream;
    fn into_iter(self) -> CollectStream { CollectStream }
}

pub struct Multi { pub n: u64 }
pub struct TargetA { pub n: u64 }
pub struct TargetB { pub n: u64 }
impl From<Multi> for TargetA {
    fn from(value: Multi) -> Self { TargetA { n: value.n } }
}
impl From<Multi> for TargetB {
    fn from(value: Multi) -> Self { TargetB { n: value.n + 1 } }
}

pub struct RefToken { pub n: u64 }
pub struct RefOut { pub n: u64 }
impl<'a> From<&'a RefToken> for RefOut {
    fn from(value: &'a RefToken) -> Self { RefOut { n: value.n + 20 } }
}
"""
            port, report = self.translate(root, text)
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["collect_borrowed"]["todo"], "method std::iter::IntoIterator::into_iter")
            generated = (port / "port.blood").read_text()
            self.assertNotIn("impl BaTrait_std_iter_IntoIterator<u64, FoldStream> for FoldSource", generated)
            self.assertNotIn("impl BaTrait_std_iter_IntoIterator<u64, CollectStream> for CollectSource", generated)
            self.assertNotIn("impl BaTrait_std_iter_IntoIterator<u64, FoldStream> for FoldStream", generated)
            self.assertNotIn("impl BaTrait_std_iter_IntoIterator<u64, CollectStream> for CollectStream", generated)
            self.assertNotIn("impl BaTrait_std_convert_Into<TargetA> for Multi", generated)
            self.assertNotIn("impl BaTrait_std_convert_Into<TargetB> for Multi", generated)
            self.assertNotIn("impl BaTrait_std_convert_Into<RefOut> for RefToken", generated)

            oracle = root / "oracle.rs"
            oracle.write_text(text + r"""
fn main() {
    println!("{} {}", collect_borrowed(&Both { start: 4 }).len(), (Both { start: 4 }).into_iter().count());
}
""")
            binary = root / "oracle"
            subprocess.run(["rustc", "--edition", "2024", oracle, "-o", binary], check=True, capture_output=True)
            self.assertEqual(subprocess.check_output([binary], text=True), "2 1\n")

    def test_unsupported_projection_and_later_adapter_stay_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, report = self.translate(root, NEGATIVE)
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["projected_capture"]["todo"], "projected iterator capture by value")
            self.assertEqual(items["filtered"]["todo"], "iterator source <I as std::iter::IntoIterator>::IntoIter")


if __name__ == "__main__":
    unittest.main()

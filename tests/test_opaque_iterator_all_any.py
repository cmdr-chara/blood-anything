import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, TOOLCHAIN, installed

POSITIVE = r"""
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
pub fn all_below<I, F>(iterable: I, f: F) -> bool
where
    I: IntoIterator<Item = u64>,
    F: FnMut(u64) -> bool,
{
    iterable.into_iter().all(f)
}
pub fn any_hit<I, F>(iterable: I, f: F) -> bool
where
    I: IntoIterator<Item = u64>,
    F: FnMut(u64) -> bool,
{
    iterable.into_iter().any(f)
}
fn below_limit(x: u64) -> bool { x < 4 }
fn is_two(x: u64) -> bool { x == 2 }
pub fn caller() -> u64 {
    let all = all_below(NumSource { start: 0, end: 4 }, below_limit);
    let any = any_hit(NumSource { start: 0, end: 4 }, is_two);
    (all as u64) * 2 + any as u64
}
pub fn self_caller() -> bool {
    any_hit(NumStream { index: 0, end: 2 }, is_two)
}
pub fn forward<I: IntoIterator<Item = u64>>(it: I) -> bool { any_hit(it, is_two) }
pub fn through_source() -> bool { forward(NumSource { start: 0, end: 4 }) }
pub fn through_stream() -> bool { forward(NumStream { index: 0, end: 4 }) }
pub fn forward2<I: IntoIterator<Item = u64>>(it: I) -> bool { forward(it) }
pub fn through2_source() -> bool { forward2(NumSource { start: 0, end: 4 }) }
pub fn through2_stream() -> bool { forward2(NumStream { index: 0, end: 4 }) }
pub fn through_arr() -> bool { forward([1, 2, 3]) }
pub fn through_range() -> bool { forward(0..3) }
pub fn wrapper<I: Iterator<Item = u64>>(it: I) -> bool { forward(it) }
pub fn via_wrapper() -> bool { wrapper(NumStream { index: 0, end: 3 }) }
"""

OVERRIDE = POSITIVE.replace(
    "    }\n}\npub fn all_below",
    """    }
    fn any<F>(&mut self, _f: F) -> bool
    where
        F: FnMut(u64) -> bool,
    {
        panic!("overridden")
    }
}
pub fn all_below""",
    1,
)
assert OVERRIDE != POSITIVE

OVERRIDE_ALL = POSITIVE.replace(
    "    }\n}\npub fn all_below",
    """    }
    fn all<F>(&mut self, _f: F) -> bool
    where
        F: FnMut(u64) -> bool,
    {
        panic!("overridden all")
    }
}
pub fn all_below""",
    1,
)
assert OVERRIDE_ALL != POSITIVE

DEEP_LEVELS = ["pub fn level0<I: IntoIterator<Item = u64>>(it: I) -> bool { level1(it) }"]
DEEP_LEVELS.extend(
    f"pub fn level{index}<I: IntoIterator<Item = u64>>(it: I) -> bool {{ level{index + 1}(it) }}"
    for index in range(1, 140)
)
DEEP_LEVELS.append("pub fn level140<I: IntoIterator<Item = u64>>(it: I) -> bool { forward(it) }")
OVERRIDE_DEEP = OVERRIDE + "\n" + "\n".join(DEEP_LEVELS) + r"""
pub fn deep() -> bool { level0(NumSource { start: 0, end: 3 }) }
"""

DIRECT_TRY_FOLD_OVERRIDE = r"""
pub struct NumStream { pub index: u64, pub end: u64 }
impl Iterator for NumStream {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.index >= self.end { None } else {
            let n = self.index;
            self.index += 1;
            Some(n)
        }
    }
    fn any<F: FnMut(u64) -> bool>(&mut self, _f: F) -> bool { false }
}
fn is_two(x: u64) -> bool { x == 2 }
pub fn direct_any<I: Iterator<Item = u64>, F: FnMut(u64) -> bool>(it: &mut I, f: F) -> bool {
    it.any(f)
}
pub fn call_direct() -> bool {
    let mut stream = NumStream { index: 0, end: 4 };
    direct_any(&mut stream, is_two)
}
pub fn forward<I: Iterator<Item = u64>>(it: &mut I) -> bool { direct_any(it, is_two) }
pub fn through() -> bool {
    let mut stream = NumStream { index: 0, end: 4 };
    forward(&mut stream)
}
pub fn forward2<I: Iterator<Item = u64>>(it: &mut I) -> bool { forward(it) }
pub fn through2() -> bool {
    let mut stream = NumStream { index: 0, end: 4 };
    forward2(&mut stream)
}
"""

NEGATIVE = POSITIVE + r"""
pub fn effect_caller() -> u64 {
    let mut seen = Vec::new();
    let result = any_hit(NumSource { start: 0, end: 5 }, |x| {
        seen.push(x);
        x == 2
    });
    let mut total = result as u64;
    for value in seen {
        total = total * 10 + value;
    }
    total
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class OpaqueIteratorAllAny(unittest.TestCase):
    def translate(self, root, text):
        source = root / "input.rs"
        source.write_text(text)
        port = root / "port"
        subprocess.run([*CLI, source, port], check=True, capture_output=True)
        return port, json.loads((port / "translation.json").read_text())

    def test_direct_generic_all_any_and_caller(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            port, report = self.translate(root, POSITIVE)
            items = {item["name"]: item for item in report["functions"]}
            for name in (
                "NumSource_into_iter", "NumStream_next", "all_below", "any_hit", "caller", "self_caller",
                "forward", "through_source", "through_stream", "forward2", "through2_source", "through2_stream",
                "wrapper", "via_wrapper",
            ):
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["through_arr"]["todo"], "standard trait witness")
            self.assertEqual(items["through_range"]["todo"], "standard trait witness")
            generated = (port / "port.blood").read_text()
            self.assertIn("impl BaTrait_std_iter_IntoIterator<u64, NumStream> for NumSource", generated)
            self.assertIn("impl BaTrait_std_iter_IntoIterator<u64, NumStream> for NumStream", generated)
            self.assertIn("while true", generated)

            oracle = root / "oracle.rs"
            oracle.write_text(POSITIVE + r"""
fn main() {
    let values = [
        all_below(NumSource { start: 0, end: 0 }, |x| x < 4),
        all_below(NumSource { start: 0, end: 4 }, |x| x < 4),
        all_below(NumSource { start: 0, end: 5 }, |x| x < 4),
        any_hit(NumSource { start: 0, end: 0 }, |x| x == 2),
        any_hit(NumSource { start: 0, end: 4 }, |x| x == 2),
        any_hit(NumStream { index: 3, end: 4 }, |x| x == 2),
        any_hit(NumStream { index: 2, end: 4 }, |x| x == 2),
        forward(NumSource { start: 3, end: 4 }),
        forward(NumStream { index: 2, end: 4 }),
        forward2(NumSource { start: 0, end: 2 }),
        forward2(NumStream { index: 1, end: 3 }),
        through_source(),
        through_stream(),
        through2_source(),
        through2_stream(),
        wrapper(NumStream { index: 2, end: 4 }),
        wrapper(NumStream { index: 3, end: 4 }),
        via_wrapper(),
    ];
    println!("{} {} {}", values.map(u8::from).iter().map(|x| x.to_string()).collect::<Vec<_>>().join(""), caller(), u8::from(self_caller()));
}
""")
            binary = root / "oracle-bin"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True, capture_output=True)
            line = subprocess.check_output([binary], text=True).strip()
            bits, caller, self_caller = line.split()
            names = [
                "all_empty", "all_before_end", "all_stops_false",
                "any_empty", "any_hit", "any_self_miss", "any_self_hit",
                "forward_source_miss", "forward_stream_hit", "forward2_source_miss", "forward2_stream_hit",
                "through_source", "through_stream", "through2_source", "through2_stream",
                "wrapper_hit", "wrapper_miss", "via_wrapper",
            ]
            assertions = []
            for name, bit in zip(names, bits):
                expected = "true" if bit == "1" else "false"
                assertions.append((name, expected))
            invocation = {
                "all_empty": "all_below<NumStream, NumSource>(move NumSource { start: 0u64, end: 0u64 }, { (x: u64) -> bool => (x < 4u64) })",
                "all_before_end": "all_below<NumStream, NumSource>(move NumSource { start: 0u64, end: 4u64 }, { (x: u64) -> bool => (x < 4u64) })",
                "all_stops_false": "all_below<NumStream, NumSource>(move NumSource { start: 0u64, end: 5u64 }, { (x: u64) -> bool => (x < 4u64) })",
                "any_empty": "any_hit<NumStream, NumSource>(move NumSource { start: 0u64, end: 0u64 }, { (x: u64) -> bool => (x == 2u64) })",
                "any_hit": "any_hit<NumStream, NumSource>(move NumSource { start: 0u64, end: 4u64 }, { (x: u64) -> bool => (x == 2u64) })",
                "any_self_miss": "any_hit<NumStream, NumStream>(move NumStream { index: 3u64, end: 4u64 }, { (x: u64) -> bool => (x == 2u64) })",
                "any_self_hit": "any_hit<NumStream, NumStream>(move NumStream { index: 2u64, end: 4u64 }, { (x: u64) -> bool => (x == 2u64) })",
                "forward_source_miss": "forward<NumStream, NumSource>(move NumSource { start: 3u64, end: 4u64 })",
                "forward_stream_hit": "forward<NumStream, NumStream>(move NumStream { index: 2u64, end: 4u64 })",
                "forward2_source_miss": "forward2<NumStream, NumSource>(move NumSource { start: 0u64, end: 2u64 })",
                "forward2_stream_hit": "forward2<NumStream, NumStream>(move NumStream { index: 1u64, end: 3u64 })",
                "through_source": "through_source()",
                "through_stream": "through_stream()",
                "through2_source": "through2_source()",
                "through2_stream": "through2_stream()",
                "wrapper_hit": "wrapper<NumStream>(move NumStream { index: 2u64, end: 4u64 })",
                "wrapper_miss": "wrapper<NumStream>(move NumStream { index: 3u64, end: 4u64 })",
                "via_wrapper": "via_wrapper()",
            }
            body = "\n".join(f"    assert {invocation[name]} == {expected}" for name, expected in assertions)
            self_expected = "true" if self_caller == "1" else "false"
            (port / "opaque_all_any_test.blood").write_text(f"""namespace baport

test "opaque all and any direct generic calls" {{
{body}
    assert caller() == {caller}u64
    assert self_caller() == {self_expected}
}}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors", "port.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            runtime = subprocess.run(
                ["blood", "--db", str(root / "native-db"), "test", "--engine", "native", "opaque_all_any_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1 passed=1 failed=0", runtime.stdout + runtime.stderr)

    def test_overridden_any_keeps_concrete_caller_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "override-oracle.rs"
            oracle.write_text(OVERRIDE + r"""
fn main() {
    assert!(std::panic::catch_unwind(|| caller()).is_err());
}
""")
            binary = root / "override-oracle-bin"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True, capture_output=True)
            subprocess.run([binary], check=True, capture_output=True)

            port, report = self.translate(root, OVERRIDE)
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["any_hit"]["todo"])
            self.assertIsNone(items["all_below"]["todo"])
            self.assertEqual(items["caller"]["todo"], "concrete trait witness")
            self.assertEqual(items["self_caller"]["todo"], "concrete trait witness")
            self.assertIsNone(items["forward"]["todo"])
            self.assertIsNone(items["forward2"]["todo"])
            for name in ("through_source", "through_stream", "through2_source", "through2_stream"):
                self.assertEqual(items[name]["todo"], "concrete trait witness", name)
            generated = (port / "port.blood").read_text()
            self.assertNotIn("impl BaTrait_std_iter_IntoIterator<u64, NumStream> for NumSource", generated)
            self.assertIn("// TODO caller", generated)
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors", "port.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_overridden_all_keeps_transitive_callers_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "override-all-oracle.rs"
            oracle.write_text(OVERRIDE_ALL + r"""
fn main() {
    assert!(std::panic::catch_unwind(|| caller()).is_err());
}
""")
            binary = root / "override-all-oracle-bin"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True, capture_output=True)
            subprocess.run([binary], check=True, capture_output=True)

            _, report = self.translate(root, OVERRIDE_ALL)
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["forward"]["todo"])
            self.assertIsNone(items["forward2"]["todo"])
            for name in ("caller", "self_caller", "through_source", "through_stream", "through2_source", "through2_stream"):
                self.assertEqual(items[name]["todo"], "concrete trait witness", name)

    def test_direct_iterator_try_fold_override_is_transitive(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "direct-try-oracle.rs"
            oracle.write_text(DIRECT_TRY_FOLD_OVERRIDE + r"""
fn main() {
    assert!(!call_direct());
    assert!(!through());
    assert!(!through2());
}
""")
            binary = root / "direct-try-oracle-bin"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True, capture_output=True)
            subprocess.run([binary], check=True, capture_output=True)

            port, report = self.translate(root, DIRECT_TRY_FOLD_OVERRIDE)
            items = {item["name"]: item for item in report["functions"]}
            for name in ("direct_any", "forward", "forward2", "call_direct", "through", "through2"):
                self.assertIsNone(items[name]["todo"], name)
            generated = (port / "port.blood").read_text()
            self.assertIn("fn any_F(mut arg0: Self, arg1: (Self_Item) -> bool) -> bool", generated)
            self.assertIn("fn any_F(mut this: NumStream, _f: (u64) -> bool) -> bool { NumStream_any(mut this, _f) }", generated)
            (port / "direct_any_override_test.blood").write_text("""namespace baport

test "direct any override" {
    assert direct_any<NumStream>(mut NumStream { index: 2u64, end: 4u64 }, is_two) == false
    assert forward<NumStream>(mut NumStream { index: 2u64, end: 4u64 }) == false
    assert forward2<NumStream>(mut NumStream { index: 2u64, end: 4u64 }) == false
    assert call_direct() == false
    assert through() == false
    assert through2() == false
}
""")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors", "port.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            runtime = subprocess.run(
                ["blood", "--db", str(root / "native-db"), "test", "--engine", "native", "direct_any_override_test.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(runtime.returncode, 0, runtime.stdout + runtime.stderr)
            self.assertIn("executed=1 passed=1 failed=0", runtime.stdout + runtime.stderr)

    def test_deep_forwarding_chain_uses_finite_fixpoint(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "deep-oracle.rs"
            oracle.write_text(OVERRIDE_DEEP + r"""
fn main() {
    assert!(std::panic::catch_unwind(|| deep()).is_err());
}
""")
            binary = root / "deep-oracle-bin"
            subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True, capture_output=True)
            subprocess.run([binary], check=True, capture_output=True)

            port, report = self.translate(root, OVERRIDE_DEEP)
            items = {item["name"]: item for item in report["functions"]}
            for name in ("forward", "forward2", "level0", "level70", "level140"):
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["deep"]["todo"], "concrete trait witness")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors", "port.blood"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_mutual_recursion_with_growing_reborrows_stops(self):
        source = POSITIVE + r"""
pub fn recurse<I: Iterator<Item = u64>>(mut it: I, n: usize) -> bool {
    if n == 0 { forward(it) } else { other(&mut it, n - 1) }
}
pub fn other<I: Iterator<Item = u64>>(it: I, n: usize) -> bool { recurse(it, n) }
"""
        with tempfile.TemporaryDirectory() as temporary:
            _, report = self.translate(Path(temporary), source)
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["forward"]["todo"])
            self.assertIsNone(items["through2_stream"]["todo"])
            self.assertIsNotNone(items["recurse"]["todo"])
            self.assertIsNotNone(items["other"]["todo"])

    def test_mutable_capture_stays_conservative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, report = self.translate(root, NEGATIVE)
            items = {item["name"]: item for item in report["functions"]}
            self.assertEqual(items["effect_caller"]["todo"], "unsupported closure capture")


if __name__ == "__main__":
    unittest.main()

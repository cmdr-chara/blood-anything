import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_typed import CLI, TOOLCHAIN, installed


SOURCE = """
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EitherOrBoth<A, B> {
    Both(A, B),
    Left(A),
    Right(B),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Either<L, R> {
    Left(L),
    Right(R),
}
impl<A, B> From<EitherOrBoth<A, B>> for Option<Either<A, B>> {
    fn from(value: EitherOrBoth<A, B>) -> Self {
        match value {
            EitherOrBoth::Left(l) => Some(Either::Left(l)),
            EitherOrBoth::Right(r) => Some(Either::Right(r)),
            EitherOrBoth::Both(..) => None,
        }
    }
}
pub enum Triple {
    Triple(i32, i32, i32),
    One(i32),
}
pub fn first_or_zero(value: Triple) -> i32 {
    match value {
        Triple::Triple(first, ..) => first,
        Triple::One(value) => value,
    }
}
pub fn last_or_zero(value: Triple) -> i32 {
    match value {
        Triple::Triple(.., last) => last,
        Triple::One(value) => value,
    }
}
pub fn middle_or_zero(value: Triple) -> i32 {
    match value {
        Triple::Triple(_, middle, ..) => middle,
        Triple::One(value) => value,
    }
}
pub fn option_present(value: Option<i32>) -> bool {
    match value {
        Some(..) => true,
        None => false,
    }
}
pub fn option_probe(n: i32) -> bool {
    option_present(if n >= 0 { Some(n) } else { None })
}
pub fn convert_left(n: i32) -> i32 {
    let converted: Option<Either<i32, i32>> = EitherOrBoth::Left::<i32, i32>(n).into();
    match converted { Some(Either::Left(x)) => x, _ => -1 }
}
pub fn convert_right(n: i32) -> i32 {
    let converted: Option<Either<i32, i32>> = EitherOrBoth::Right::<i32, i32>(n).into();
    match converted { Some(Either::Right(x)) => x, _ => -1 }
}
pub fn convert_both(n: i32) -> i32 {
    let converted: Option<Either<i32, i32>> = EitherOrBoth::Both::<i32, i32>(n, 1).into();
    match converted { None => 0, Some(_) => -1 }
}
"""


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class TupleVariantPatterns(unittest.TestCase):
    def test_rest_patterns_and_generic_conversion(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        source = root / "patterns.rs"
        source.write_text(SOURCE)
        oracle = root / "oracle.rs"
        oracle.write_text(SOURCE + """
fn main() {
    assert_eq!(convert_left(-4), -4);
    assert_eq!(convert_right(9), 9);
    assert_eq!(convert_both(5), 0);
    assert_eq!(first_or_zero(Triple::Triple(7, 8, 9)), 7);
    assert_eq!(first_or_zero(Triple::Triple(-1, 0, 0)), -1);
    assert_eq!(first_or_zero(Triple::One(3)), 3);
    assert_eq!(last_or_zero(Triple::Triple(7, 8, 9)), 9);
    assert_eq!(last_or_zero(Triple::One(3)), 3);
    assert_eq!(middle_or_zero(Triple::Triple(7, 8, 9)), 8);
    assert_eq!(middle_or_zero(Triple::One(3)), 3);
    assert!(option_present(Some(0)));
    assert!(!option_present(None));
    assert!(option_probe(0));
    assert!(!option_probe(-1));
    let direct: Option<Either<u64, String>> = EitherOrBoth::Left::<u64, String>(12).into();
    assert_eq!(direct, Some(Either::Left(12)));
    let direct: Option<Either<u64, String>> = EitherOrBoth::Both::<u64, String>(12, "x".into()).into();
    assert_eq!(direct, None);
}
""")
        binary = root / "oracle"
        subprocess.run(["rustc", f"+{TOOLCHAIN}", oracle, "-o", binary], check=True)
        subprocess.run([binary], check=True, capture_output=True)

        port = root / "port"
        subprocess.run([*CLI, source, port, "--verify", "--edges", "--count", "96"], check=True)
        report = json.loads((port / "translation.json").read_text())
        todos = {item["name"]: item["todo"] for item in report["functions"]}
        self.assertIsNone(todos["std__option__Option_Either_A__B___from"])
        self.assertIsNone(todos["first_or_zero"])
        self.assertIsNone(todos["last_or_zero"])
        self.assertIsNone(todos["middle_or_zero"])
        self.assertIsNone(todos["option_present"])
        self.assertCountEqual(report["verified_symbols"], ["convert_left", "convert_right", "convert_both"])
        self.assertEqual(report["verified_samples"], 288)
        subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db"], cwd=port, check=True)
        (port / "tuple_variants_test.blood").write_text("""
namespace baport
test "tuple variant rest patterns and direct generic conversion" {
    assert convert_left(-4) == -4
    assert convert_right(9) == 9
    assert convert_both(5) == 0
    assert first_or_zero(Triple.Triple { field0: 7, field1: 8, field2: 9 }) == 7
    assert first_or_zero(Triple.One { field0: 3 }) == 3
    assert last_or_zero(Triple.Triple { field0: 7, field1: 8, field2: 9 }) == 9
    assert last_or_zero(Triple.One { field0: 3 }) == 3
    assert middle_or_zero(Triple.Triple { field0: 7, field1: 8, field2: 9 }) == 8
    assert middle_or_zero(Triple.One { field0: 3 }) == 3
    assert option_present(Option<i32>.Some(0))
    assert !option_present(Option<i32>.None)
    assert option_probe(0)
    assert !option_probe(-1)
    let left = std__option__Option_Either_A__B___from<u64, str>(move EitherOrBoth<u64, str>.Left { field0: 12 })
    match left { .Some(.Left { field0: x }) => assert x == 12, _ => assert false }
    let both = std__option__Option_Either_A__B___from<u64, str>(move EitherOrBoth<u64, str>.Both { field0: 12, field1: "x" })
    match both { .None => assert true, _ => assert false }
    let specialized = std__option__Option_Either_A__B___from__i32_i32(move EitherOrBoth<i32, i32>.Right { field0: 4 })
    match specialized { .Some(.Right { field0: x }) => assert x == 4, _ => assert false }
}
""")
        env = os.environ.copy()
        env["BLOOD_NO_VERDICT_CACHE"] = "1"
        subprocess.run(["blood", "test", "--engine", "native", "--db", root / "native.db"], cwd=port, check=True, env=env)

    def test_real_itertools_conversion(self):
        checkout = Path(os.environ.get("ITERTOOLS_CHECKOUT", "/home/ubuntu/repos/clones/itertools"))
        if not (checkout / "Cargo.toml").is_file():
            self.skipTest("pinned itertools checkout unavailable")
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        oracle = root / "oracle"
        (oracle / "src").mkdir(parents=True)
        (oracle / "Cargo.toml").write_text(f"""
[package]
name = "itertools-conversion-oracle"
version = "0.1.0"
edition = "2021"
[dependencies]
itertools = {{ path = {str(checkout)!r} }}
either = "1.19.0"
""")
        (oracle / "src/main.rs").write_text("""
use either::Either;
use itertools::EitherOrBoth;
fn main() {
    let left: Option<Either<u64, String>> = EitherOrBoth::Left::<u64, String>(12).into();
    assert_eq!(left, Some(Either::Left(12)));
    let right: Option<Either<u64, String>> = EitherOrBoth::Right::<u64, String>("x".into()).into();
    assert_eq!(right, Some(Either::Right("x".into())));
    let both: Option<Either<u64, String>> = EitherOrBoth::Both::<u64, String>(12, "x".into()).into();
    assert_eq!(both, None);
}
""")
        subprocess.run(["cargo", f"+{TOOLCHAIN}", "run", "-q"], cwd=oracle, check=True)

        port = root / "port"
        subprocess.run([*CLI, checkout / "Cargo.toml", port], check=True)
        report = json.loads((port / "translation.json").read_text())
        item = next(item for item in report["functions"] if item["name"] == "std__option__Option_either__Either_A__B___from")
        self.assertIsNone(item["todo"])
        subprocess.run(["blood", "check", "--json", "--all-errors", "--db", root / "check.db"], cwd=port, check=True)
        (port / "tuple_conversion_test.blood").write_text("""
namespace baport
test "real itertools EitherOrBoth conversion" {
    let left = std__option__Option_either__Either_A__B___from<u64, str>(move EitherOrBoth<u64, str>.Left { field0: 12 })
    match left { .Some(.Left { field0: x }) => assert x == 12, _ => assert false }
    let right = std__option__Option_either__Either_A__B___from<u64, str>(move EitherOrBoth<u64, str>.Right { field0: "x" })
    match right { .Some(.Right { field0: x }) => assert x == "x", _ => assert false }
    let both = std__option__Option_either__Either_A__B___from<u64, str>(move EitherOrBoth<u64, str>.Both { field0: 12, field1: "x" })
    match both { .None => assert true, _ => assert false }
}
""")
        env = os.environ.copy()
        env["BLOOD_NO_VERDICT_CACHE"] = "1"
        subprocess.run(["blood", "test", "--engine", "native", "--db", root / "native.db", "-k", "real itertools"], cwd=port, check=True, env=env)


if __name__ == "__main__":
    unittest.main()

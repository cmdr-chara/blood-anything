import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
CHECKOUT = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones" / "itertools"))

STORED_SOURCE = r'''
pub fn local_return(x: u64) -> u64 {
    let f = |v: u64| -> Option<u64> {
        let y = if v == 0 { 1 } else { v.checked_add(1)? };
        Some(y * 2)
    };
    match f(x) { Some(v) => v, None => 1000 }
}
pub fn twice(x: u64) -> u64 {
    let f = |v: u64| -> Option<u64> {
        let y = v.checked_add(1)?;
        Some(y + 1)
    };
    let a = f(x);
    let b = f(x);
    match (a, b) { (Some(x), Some(y)) => x * 100 + y, _ => 0 }
}


pub fn annotated(x: u64) -> u64 {
    let f: fn(u64) -> Option<u64> = |v| {
        let y = v.checked_add(1)?;
        Some(y)
    };
    match f(x) { Some(v) => v, None => 0 }
}
pub fn mutable_param(x: u64) -> u64 {
    let f = |mut v: u64| -> Option<u64> {
        v = v.checked_add(1)?;
        Some(v * 2)
    };
    match f(x) { Some(v) => v, None => 0 }
}
pub fn capture(x: u64, add: u64) -> u64 {
    let f = |v: u64| -> Option<u64> {
        let y = v.checked_add(add)?;
        Some(y)
    };
    match f(x) { Some(v) => v, None => 0 }
}
pub fn nonscalar(x: Vec<u64>) -> u64 {
    let f = |v: Vec<u64>| -> Option<u64> {
        let y = v.len().checked_add(1)?;
        Some(y as u64)
    };
    match f(x) { Some(v) => v, None => 0 }
}

pub fn nested_try_fold(x: u64) -> u64 {
    let f = |v: u64| -> Option<u64> {
        let folded = [1u64].iter().try_fold(v, |acc, y| Some(acc.checked_add(*y)?));
        match folded { Some(z) => z.checked_add(1), None => Some(0) }
    };
    match f(x) { Some(v) => v, None => 999 }
}
pub fn result_try(x: u64) -> u64 {
    let f = |v: u64| -> Result<u64, u64> {
        let y = v.checked_add(1).ok_or(9u64)?;
        Ok(y)
    };
    match f(x) { Ok(v) => v, Err(_) => 0 }
}
'''

STORED_ORACLE_MAIN = r'''
fn main() {
    println!("lr0:{}", local_return(0));
    println!("lr5:{}", local_return(5));
    println!("lrmax:{}", local_return(u64::MAX));
    println!("ann5:{}", annotated(5));
    println!("annmax:{}", annotated(u64::MAX));
    println!("mp3:{}", mutable_param(3));
    println!("mpmax:{}", mutable_param(u64::MAX));
    println!("tw5:{}", twice(5));
    println!("twmax:{}", twice(u64::MAX));
}
'''

REAL_ORACLE = r'''
use itertools::Itertools;

fn checked_binomial(mut n: usize, mut k: usize) -> Option<usize> {
    if n < k { return Some(0); }
    k = (n - k).min(k);
    let mut c = 1;
    for i in 1..=k {
        c = (c / i)
            .checked_mul(n)?
            .checked_add((c % i).checked_mul(n)? / i)?;
        n -= 1;
    }
    Some(c)
}
fn remaining_for(n: usize, first: bool, indices: &[usize]) -> Option<usize> {
    let count = |n: usize, k: usize| {
        let positions = if n == 0 { k.saturating_sub(1) } else { (n - 1).checked_add(k)? };
        checked_binomial(positions, k)
    };
    let k = indices.len();
    if first {
        count(n, k)
    } else {
        indices.iter().enumerate().try_fold(0usize, |sum, (i, n0)| {
            sum.checked_add(count(n - 1 - *n0, k - i)?)
        })
    }
}
fn opt(value: Option<usize>) -> String {
    match value { Some(value) => value.to_string(), None => "none".to_string() }
}
fn main() {
    let direct = [
        (4usize, true, vec![]),
        (4, true, vec![0, 0]),
        (4, false, vec![0, 0]),
        (4, false, vec![1, 1]),
        (0, true, vec![0, 0]),
        (usize::MAX, false, vec![0]),
        (usize::MAX, true, vec![0, 0]),
        (usize::MAX, false, vec![0, 0]),
    ];
    for (index, (n, first, indices)) in direct.iter().enumerate() {
        println!("d{index}:{}", opt(remaining_for(*n, *first, indices)));
    }
    let c0 = (0u64..3).combinations_with_replacement(2);
    println!("c0low:{}", c0.size_hint().0);
    println!("c0up:{}", opt(c0.size_hint().1));
    let mut c1 = (0u64..3).combinations_with_replacement(2);
    assert!(c1.next().is_some());
    println!("c1low:{}", c1.size_hint().0);
    println!("c1up:{}", opt(c1.size_hint().1));
    println!("c1count:{}", c1.count());
    println!("constructcount:{}", (0u64..3).combinations_with_replacement(2).count());
    let mut emptying = (0..1).combinations_with_replacement(3);
    assert!(emptying.next().is_some());
    println!("emptyingcount:{}", emptying.count());
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
        and (CHECKOUT / "Cargo.toml").is_file()
    )


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


def parse_oracle(output):
    values = {}
    for line in output.splitlines():
        key, value = line.split(":", 1)
        values[key] = None if value == "none" else int(value)
    return values


def option_text(value):
    return "Option<u64>.None" if value is None else f"Option<u64>.Some({value})"


@unittest.skipUnless(installed(), "requires Blood, pinned rustc-dev and the itertools checkout")
class StoredOptionClosure(unittest.TestCase):
    def test_captureless_option_closure_is_closure_local(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(STORED_SOURCE + STORED_ORACLE_MAIN)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle_source, "-o", root / "oracle"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            oracle_run = subprocess.run([root / "oracle"], capture_output=True, text=True)
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            expected = parse_oracle(oracle_run.stdout)

            source = root / "stored.rs"
            source.write_text(STORED_SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["local_return"]["todo"])
            self.assertIsNone(items["twice"]["todo"])
            self.assertIsNone(items["mutable_param"]["todo"])
            self.assertIsNone(items["annotated"]["todo"])
            self.assertEqual(items["capture"]["todo"], "non-Result ?")
            self.assertEqual(items["nonscalar"]["todo"], "non-scalar closure argument")
            self.assertEqual(items["nested_try_fold"]["todo"], "try_fold is not the function result")
            self.assertIsNotNone(items["result_try"]["todo"])

            test = port / "storedfn_test.blood"
            test.write_text(
                "namespace baport\n\n"
                'test "stored option closures" {\n'
                f"    assert local_return(0) == {expected['lr0']}\n"
                f"    assert local_return(5) == {expected['lr5']}\n"
                f"    assert local_return(18446744073709551615) == {expected['lrmax']}\n"
                f"    assert annotated(5) == {expected['ann5']}\n"
                f"    assert annotated(18446744073709551615) == {expected['annmax']}\n"
                f"    assert mutable_param(3) == {expected['mp3']}\n"
                f"    assert mutable_param(18446744073709551615) == {expected['mpmax']}\n"
                f"    assert twice(5) == {expected['tw5']}\n"
                f"    assert twice(18446744073709551615) == {expected['twmax']}\n"
                "}\n"
            )
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=blood_env(),
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env=blood_env(),
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_real_crate_remaining_for_and_generic_callers(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="cwroracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            (root / "oracle/src/main.rs").write_text(REAL_ORACLE)
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            expected = parse_oracle(oracle_run.stdout)

            port = root / "port"
            translated = subprocess.run([*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(items["combinations_with_replacement::remaining_for"]["todo"])
            self.assertIsNone(
                items["<combinations_with_replacement::CombinationsWithReplacementGeneric<I, Idx> as std::iter::Iterator>::size_hint"]["todo"]
            )
            self.assertIsNone(
                items["<combinations_with_replacement::CombinationsWithReplacementGeneric<I, Idx> as std::iter::Iterator>::count"]["todo"]
            )

            scaffold = r'''
namespace baport

struct Nums { index: u64, end: u64 }

impl BaTrait_std_iter_Iterator<u64> for Nums {
    fn all_G(mut arg0: Self, arg1: (move u64) -> bool) -> bool {
        let acc: bool = true
        while arg0.index < arg0.end {
            let item = arg0.index
            arg0.index += 1
            if !arg1(item) { acc = false
            break }
        }
        acc
    }
    fn count(move arg0: Self) -> u64 { arg0.end - arg0.index }
    fn find__Self_Item_____bool(mut arg0: Self, arg1: (u64) -> bool) -> Option<u64> {
        let found: Option<u64> = .None
        while arg0.index < arg0.end {
            let item = arg0.index
            arg0.index += 1
            if arg1(item) { found = .Some(item)
            break }
        }
        found
    }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_eq(a: u64, b: u64) -> bool { a == b }
    fn item_ne(a: u64, b: u64) -> bool { a != b }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering {
        if arg0 < arg1 { Ext_std__cmp__Ordering.Less } else if arg0 == arg1 { Ext_std__cmp__Ordering.Equal } else { Ext_std__cmp__Ordering.Greater }
    }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> {
        let out: Vec<u64> = []
        while arg0.index < arg0.end {
            out.push(arg0.index)
            arg0.index += 1
        }
        out
    }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn last(move arg0: Self) -> Option<u64> {
        if arg0.index < arg0.end { .Some(arg0.end - 1) } else { .None }
    }
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.index < arg0.end {
            let item = arg0.index
            arg0.index += 1
            .Some(item)
        } else { .None }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        if arg0.index + arg1 < arg0.end {
            arg0.index += arg1 + 1
            .Some(arg0.index - 1)
        } else {
            arg0.index = arg0.end
            .None
        }
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) { (arg0.end - arg0.index, .Some(arg0.end - arg0.index)) }
}
'''
            lines = [scaffold]
            lines.extend(
                [
                    "",
                    "fn cwr_manual(n: u64, k: u64, advance: u64) -> CombinationsWithReplacementGeneric<Nums, Vec<u64>, u64> {",
                    "    let indices: Vec<u64> = []",
                    "    let i: u64 = 0",
                    "    while i < k {",
                    "        indices.push(0)",
                    "        i += 1",
                    "    }",
                    "    let buffered: Vec<u64> = []",
                    "    let remaining: u64 = n",
                    "    let first: bool = true",
                    "    if advance == 1 {",
                    '        buffered.push(0)',
                    "        remaining = n - 1",
                    "        first = false",
                    "    }",
                    "    CombinationsWithReplacementGeneric<Nums, Vec<u64>, u64> {",
                    "        indices: move indices,",
                    "        pool: LazyBuffer<Nums, u64> {",
                    "            it: Ext_std__iter__Fuse<Nums> { iter: Option<Nums>.Some(Nums { index: n - remaining, end: n }) },",
                    "            buffer: move buffered,",
                    "        },",
                    "        first: first,",
                    "    }",
                    "}",
                    "",
                    'test "remaining for direct and generic callers" {',
                ]
            )
            direct_args = [
                (4, "true", "[]"),
                (4, "true", "[0, 0]"),
                (4, "false", "[0, 0]"),
                (4, "false", "[1, 1]"),
                (0, "true", "[0, 0]"),
                (18446744073709551615, "false", "[0]"),
                (18446744073709551615, "true", "[0, 0]"),
                (18446744073709551615, "false", "[0, 0]"),
            ]
            for index, ((n, first, indices), key) in enumerate(zip(direct_args, [f"d{i}" for i in range(8)])):
                lines.append(f"    assert remaining_for_2({n}, {first}, {indices}) == {option_text(expected[key])}")
            lines.extend(
                [
                    "",
                    "    let c0 = cwr_manual(3, 2, 0)",
                    f"    assert combinations_with_replacement__CombinationsWithReplacementGeneric_I__Idx__size_hint<u64, Nums, Vec<u64>>(c0) == ({expected['c0low']}, {option_text(expected['c0up'])})",
                    "    let c1 = cwr_manual(3, 2, 1)",
                    f"    assert combinations_with_replacement__CombinationsWithReplacementGeneric_I__Idx__size_hint<u64, Nums, Vec<u64>>(c1) == ({expected['c1low']}, {option_text(expected['c1up'])})",
                    "    let c2 = cwr_manual(3, 2, 1)",
                    f"    assert combinations_with_replacement__CombinationsWithReplacementGeneric_I__Idx__count<u64, Nums, Vec<u64>>(move c2) == {expected['c1count']}",
                    "    let emptying = cwr_manual(1, 3, 1)",
                    f"    assert combinations_with_replacement__CombinationsWithReplacementGeneric_I__Idx__count<u64, Nums, Vec<u64>>(move emptying) == {expected['emptyingcount']}",
                    "",
                    "    let constructed = combinations_with_replacement<u64, Nums>(move Nums { index: 0, end: 3 }, 2)",
                    f"    assert combinations_with_replacement__CombinationsWithReplacementGeneric_I__Idx__count<u64, Nums, Vec<u64>>(move constructed) == {expected['constructcount']}",
                    "}",
                ]
            )
            test = port / "cwr_test.blood"
            test.write_text("\n".join(lines) + "\n")
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=blood_env(),
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", result.stdout)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env=blood_env(),
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()

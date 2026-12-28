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


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
        and (CHECKOUT / "Cargo.toml").is_file()
    )


@unittest.skipUnless(installed(), "requires Blood, pinned rustc-dev and the itertools checkout")
class OwnedVecRFold(unittest.TestCase):
    def test_put_back_n_fold_real_crate_direct_generic(self):
        cases = [
            (["a", "b", "c"], ["d", "e"]),
            (["a", "b"], []),
            ([], ["d", "e"]),
            ([], []),
        ]
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="rfoldoracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            main = """
use itertools::{put_back_n, Itertools};

fn combine(mut acc: String, item: String) -> String {
    acc.push('|');
    acc.push_str(&item);
    acc
}

fn run(top: &[&str], tail: &[&str]) -> String {
    let mut it = put_back_n(tail.iter().map(|x| x.to_string()).collect::<Vec<_>>().into_iter());
    for value in top {
        it.put_back(value.to_string());
    }
    it.fold("x".to_string(), combine)
}

fn main() {
    println!("{}", run(&["a", "b", "c"], &["d", "e"]));
    println!("{}", run(&["a", "b"], &[]));
    println!("{}", run(&[], &["d", "e"]));
    println!("{}", run(&[], &[]));
    for len in 0..=5 {
        for bits in 0..1u32 << len {
            let values = (0..len).map(|i| if bits & (1 << i) == 0 {
                String::from("alpha")
            } else {
                String::from("beta")
            }).collect::<Vec<_>>();
            let iter = || values.clone().into_iter();
            println!("{} {} {} {} {} {}", len, bits,
                iter().position_max().unwrap_or(99), iter().position_min().unwrap_or(99),
                iter().position_max_by(|a,b| b.cmp(a)).unwrap_or(99),
                iter().position_min_by(|a,b| b.cmp(a)).unwrap_or(99));
        }
    }
}
"""
            (root / "oracle/src/main.rs").write_text(main)
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            expected = oracle_run.stdout.splitlines()
            positions = expected[len(cases):]
            self.assertEqual(len(positions), 63)

            port = root / "port"
            translated = subprocess.run(
                [*CLI, CHECKOUT / "Cargo.toml", port],
                capture_output=True,
                text=True,
            )
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            self.assertIsNone(
                items["<put_back_n_impl::PutBackN<I> as std::iter::Iterator>::fold"]["todo"]
            )

            scaffold = (ROOT / "tests/owned_vec_rfold_scaffold.blood").read_text()
            lines = [scaffold, 'test "put back n fold direct generic" {']
            for index, ((top, tail), want) in enumerate(zip(cases, expected)):
                top_values = ", ".join(f'"{value}".clone()' for value in top)
                tail_values = ", ".join(f'"{value}".clone()' for value in reversed(tail))
                lines.extend([
                    f"    {{ let pb{index}: PutBackN<Tail, str> = PutBackN<Tail, str> {{ top: [{top_values}], iter: Tail {{ items: [{tail_values}] }} }}",
                    f"      let out{index}: str = put_back_n_impl__PutBackN_I__fold<str, Tail, str>(move pb{index}, \"x\".clone(), combine)",
                    f"      assert out{index} == {json.dumps(want)} }}",
                ])
            lines.append("}")
            lines.extend([
                "impl BaTrait_std_cmp_Eq for str {}",
                "impl BaTrait_Itertools<str> for Tail {}",
                "priv fn descending(a: str, b: str) -> Ext_std__cmp__Ordering {",
                "    BaTrait_std_iter_Iterator.item_cmp<Tail>(b, a)",
                "}",
                'test "extremal positions of owned strings" {',
            ])
            methods = ("position_max", "position_min", "position_max_by", "position_min_by")
            for row in positions:
                length, bits, *results = map(int, row.split())
                values = ["beta" if bits & (1 << i) else "alpha" for i in range(length)]
                elements = ", ".join(f'"{value}".clone()' for value in reversed(values))
                for method, result in zip(methods, results, strict=True):
                    callback = ", descending" if method.endswith("_by") else ""
                    call = f"{method}<str, Tail>(move Tail {{ items: [{elements}] }}{callback})"
                    want = ".None" if result == 99 else f".Some({result}u64)"
                    lines.append(f"    assert {call} == Option<u64>{want}")
            lines.append("}")
            test = port / "owned_vec_rfold_test.blood"
            test.write_text("\n".join(lines) + "\n")
            env = {
                **os.environ,
                "BLOOD_NO_VERDICT_CACHE": "1",
            }
            result = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "test-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("listed=0 picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0", result.stdout)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

            negative = root / "negative"
            (negative / "src").mkdir(parents=True)
            (negative / "Cargo.toml").write_text(
                '[package]\nname="rfoldnegative"\nversion="0.1.0"\nedition="2021"\n'
            )
            (negative / "src/lib.rs").write_text(
                'pub fn deque(values: std::collections::VecDeque<i32>) -> i32 {\n'
                '    values.into_iter().rfold(0, |acc, x| acc + x)\n'
                '}\n'
            )
            negative_port = root / "negative-port"
            negative_run = subprocess.run(
                [*CLI, negative / "Cargo.toml", negative_port],
                capture_output=True,
                text=True,
            )
            self.assertEqual(negative_run.returncode, 0, negative_run.stdout + negative_run.stderr)
            negative_report = json.loads((negative_port / "translation.json").read_text())
            negative_items = {item["rust"]: item for item in negative_report["functions"]}
            self.assertEqual(negative_items["deque"]["todo"], "iterator terminal rfold")


if __name__ == "__main__":
    unittest.main()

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


def installed():
    if not shutil.which("rustup") or not shutil.which("blood"):
        return False
    return TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)


SOURCE = r'''
pub struct Counter {
    value: u32,
}

pub fn nonempty(s: &str) -> Vec<&str> {
    s.split(',').filter(|c| !c.is_empty()).collect()
}

pub fn separators(s: &str) -> Vec<&str> {
    s.split(['/', ',']).filter(|p| !p.is_empty() && *p != ".").collect()
}

pub fn odd<'a>(counter: &mut Counter, s: &'a str) -> Vec<&'a str> {
    s.split(',')
        .filter(|_| {
            counter.value += 1;
            counter.value % 2 == 1
        })
        .collect()
}

pub fn capture_order(s: &str) -> Vec<&str> {
    let mut separator = ',';
    let _ = separator;
    s.split({
        separator = ';';
        separator
    })
    .filter(move |part| !part.is_empty() && separator == ';')
    .collect()
}

pub fn stored<'a>(s: &'a str) -> Vec<&'a str> {
    let it = s.split(',');
    it.filter(|c| !c.is_empty()).collect()
}

fn keep(part: &&str) -> bool {
    !part.is_empty()
}

pub fn effectful_predicate<'a>(counter: &mut Counter, s: &'a str) -> Vec<&'a str> {
    s.split(',').filter({ counter.value += 1; keep }).collect()
}
'''

ORACLE = SOURCE + r'''
fn main() {
    assert_eq!(nonempty(",a,,bé🙂,,"), vec!["a", "bé🙂"]);
    assert_eq!(nonempty(""), Vec::<&str>::new());
    assert_eq!(nonempty(",,"), Vec::<&str>::new());
    assert_eq!(separators("a/,./b,,é"), vec!["a", "b", "é"]);
    assert_eq!(separators("./../x"), vec!["..", "x"]);
    let mut counter = Counter { value: 0 };
    assert_eq!(odd(&mut counter, "a,,c,d"), vec!["a", "c"]);
    assert_eq!(counter.value, 4);
    let mut counter = Counter { value: 0 };
    assert_eq!(odd(&mut counter, "x,,é🙂,"), vec!["x", "é🙂"]);
    assert_eq!(counter.value, 4);
    assert_eq!(capture_order("a;;b"), vec!["a", "b"]);
    assert_eq!(capture_order(",a;;é🙂"), vec![",a", "é🙂"]);
    assert_eq!(effectful_predicate(&mut counter, "a,,b"), vec!["a", "b"]);
    assert_eq!(counter.value, 5);
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class SplitFilterCollect(unittest.TestCase):
    def test_filter_collect(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle = root / "oracle.rs"
            oracle.write_text(ORACLE)
            compile_result = subprocess.run(
                ["rustc", "+" + TOOLCHAIN, "--edition", "2024", oracle, "-o", root / "oracle-bin"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(compile_result.returncode, 0, compile_result.stderr)
            subprocess.run([root / "oracle-bin"], check=True)

            input_rs = root / "input.rs"
            input_rs.write_text(SOURCE)
            port = root / "port"
            subprocess.run([*CLI, input_rs, port], check=True)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["nonempty", "separators", "odd", "capture_order"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertIsNotNone(items["stored"]["todo"])
            self.assertIsNotNone(items["effectful_predicate"]["todo"])

            (port / "split_filter_test.blood").write_text('''namespace baport
test "split filter collect" {
    assert nonempty(",a,,bé🙂,,") == ["a", "bé🙂"]
    assert nonempty("") == []
    assert nonempty(",,") == []
    assert separators("a/,./b,,é") == ["a", "b", "é"]
    assert separators("./../x") == ["..", "x"]
    let first = Counter { value: 0u32 }
    assert odd(mut first, "a,,c,d") == ["a", "c"]
    assert first.value == 4u32
    let second = Counter { value: 0u32 }
    assert odd(mut second, "x,,é🙂,") == ["x", "é🙂"]
    assert second.value == 4u32
    assert capture_order("a;;b") == ["a", "b"]
    assert capture_order(",a;;é🙂") == [",a", "é🙂"]
}
''')
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native.db", "split_filter_test.blood"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout + native.stderr)

            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check.db"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()

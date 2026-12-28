import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

import unittest

ROOT = Path(__file__).resolve().parent.parent
LIB = '''
pub fn make_scan<'a>(data: &'a [f64]) -> impl Iterator<Item = f64> + 'a {
    data.iter().scan(0.0f64, |acc, x| {
        *acc += *x;
        Some(*acc)
    })
}

pub fn consume_scan_while() -> f64 {
    let data = [1.0f64, 2.0, 3.0];
    let mut it = make_scan(&data);
    let mut total = 0.0;
    while let Some(x) = it.next() {
        total += x;
    }
    total
}

pub fn scan_resume_after_none() -> f64 {
    let data = [1.0f64, 2.0, 3.0];
    let mut it = data.iter().scan(0.0f64, |acc, x| {
        *acc += *x;
        if *x == 2.0 { None } else { Some(*acc) }
    });
    let a = it.next().unwrap_or(0.0);
    let b = it.next().unwrap_or(77.0);
    let c = it.next().unwrap_or(0.0);
    a * 10000.0 + b * 100.0 + c
}

pub fn scan_first_only() -> f64 {
    let data = [1.0f64, 2.0];
    let mut it = data.iter().scan(0.0f64, |acc, x| {
        if *x == 2.0 {
            panic!("second element must not evaluate eagerly");
        }
        *acc += *x;
        Some(*acc)
    });
    it.next().unwrap_or(0.0)
}

pub fn make_weighted<'a>(data: &'a [f64], factor: f64) -> impl Iterator<Item = f64> + 'a {
    data.iter().scan(0.0f64, move |acc, x| {
        *acc += *x * factor;
        Some(*acc)
    })
}

pub fn consume_weighted() -> f64 {
    let data = [1.0f64, 2.0, 3.0];
    let mut it = make_weighted(&data, 2.0);
    let mut total = 0.0;
    while let Some(x) = it.next() {
        total += x;
    }
    total
}

pub fn capture_relay() -> f64 {
    let data = [1.0f64, 2.0];
    let scale = 3.0f64;
    let mut it = data.iter().scan(0.0f64, move |acc, x| {
        *acc += *x * scale;
        Some(*acc)
    });
    let a = it.next().unwrap_or(0.0);
    let b = it.next().unwrap_or(0.0);
    a * 10.0 + b
}

pub fn enum_scan() -> f64 {
    let data = [2.0f64, 5.0, 3.0];
    let window: usize = 2;
    let alpha = 0.5f64;
    let mut it = data.iter().enumerate().scan(0.0f64, move |ma, (i, x)| {
        *ma = if i <= window {
            f64::midpoint(*ma, *x)
        } else {
            alpha * *x + (1.0 - alpha) * *ma
        };
        Some(*ma)
    });
    let mut total = 0.0;
    while let Some(v) = it.next() {
        total += v;
    }
    total
}

trait Bump {
    fn bump(&mut self);
}
impl Bump for usize {
    fn bump(&mut self) {
        *self += 1;
    }
}

pub fn capture_autoborrow_negative() -> f64 {
    let data = [1.0f64, 2.0];
    let mut count = 0usize;
    let mut it = data.iter().scan(0.0f64, move |acc, x| {
        count.bump();
        *acc += *x;
        Some(*acc)
    });
    it.next().unwrap_or(0.0)
}

pub fn collision_two_closures() -> f64 {
    let data = [1.0f64, 2.0, 3.0];
    let mut add = data.iter().scan(0.0f64, |acc, x| {
        *acc += *x;
        Some(*acc)
    });
    let mut mul = data.iter().scan(1.0f64, |acc, x| {
        *acc *= *x;
        Some(*acc)
    });
    let a1 = add.next().unwrap_or(0.0);
    let m1 = mul.next().unwrap_or(0.0);
    let a2 = add.next().unwrap_or(0.0);
    let m2 = mul.next().unwrap_or(0.0);
    a1 * 1000.0 + m1 * 100.0 + a2 * 10.0 + m2
}
'''


def oracle():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "src").mkdir()
        (root / "Cargo.toml").write_text(
            '[package]\nname = "scanor"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (root / "src" / "lib.rs").write_text(LIB)
        main = (
            'fn main() { println!("{}|{}|{}|{}|{}|{}|{}", scanor::consume_scan_while(),'
            " scanor::scan_resume_after_none(), scanor::scan_first_only(),"
            ' scanor::collision_two_closures(), scanor::consume_weighted(),'
            ' scanor::capture_relay(), scanor::enum_scan()); }\n'
        )
        (root / "src" / "main.rs").write_text(main)
        out = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "cargo", "run", "--quiet"],
            cwd=root, capture_output=True, text=True, timeout=240,
        )
        assert out.returncode == 0, out.stderr
        return [float(x) for x in out.stdout.strip().split("|")]


def installed():
    return shutil.which("rustup") and shutil.which("blood")


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc nightly")
class ScanValue(unittest.TestCase):
    def test_linear_witness_negatives(self):
        lib = """
pub fn exponential_moving_average(
    stock_prices: impl Iterator<Item = f64>,
    window_size: usize,
) -> Result<impl Iterator<Item = f64>, &'static str> {
    if window_size == 0 {
        return Err("window_size must be > 0");
    }
    let alpha = 2.0 / (1.0 + window_size as f64);
    let iter = stock_prices
        .enumerate()
        .scan(0.0_f64, move |moving_average, (i, stock_price)| {
            *moving_average = if i <= window_size {
                if i == 0 {
                    stock_price
                } else {
                    f64::midpoint(*moving_average, stock_price)
                }
            } else {
                alpha * stock_price + (1.0 - alpha) * *moving_average
            };
            Some(*moving_average)
        });
    Ok(iter)
}

pub fn path_negative() -> f64 {
    let prices = vec![2.0f64, 5.0, 3.0];
    let cursor = prices.into_iter();
    let mut total = 0.0;
    if let Ok(it) = exponential_moving_average(cursor, 3) {
        for x in it {
            total += x;
        }
    }
    total
}

struct Holder {
    cursor: std::vec::IntoIter<f64>,
}

pub fn field_negative() -> f64 {
    let prices = vec![2.0f64, 5.0];
    let holder = Holder { cursor: prices.into_iter() };
    let mut total = 0.0;
    if let Ok(it) = exponential_moving_average(holder.cursor, 3) {
        for x in it {
            total += x;
        }
    }
    total
}

pub fn reborrow_negative() -> f64 {
    let prices = vec![2.0f64, 5.0];
    let mut cursor = prices.into_iter();
    let borrowed = &mut cursor;
    let _ = borrowed.next();
    let mut total = 0.0;
    if let Ok(it) = exponential_moving_average(cursor, 3) {
        for x in it {
            total += x;
        }
    }
    total
}
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname = "linprobe"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (root / "src" / "lib.rs").write_text(lib)
            target = root / "out"
            subprocess.run(
                ["python3", str(ROOT / "skills/blood-anything/scripts/ba.py"),
                 "translate", str(root / "Cargo.toml"), str(target), "--rustc"],
                capture_output=True, timeout=300, check=True,
            )
            data = json.loads((target / "translation.json").read_text())
            blocked = {f["rust"]: f["todo"] for f in data["functions"] if f["todo"]}
            for negative in ["path_negative", "field_negative", "reborrow_negative"]:
                self.assertIn(negative, blocked)
                self.assertIn("moves", blocked[negative])

    def test_scan_as_value(self):
        vals = oracle()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname = "scanor"\nversion = "0.1.0"\nedition = "2021"\n'
            )
            (root / "src" / "lib.rs").write_text(LIB)
            target = root / "out"
            subprocess.run(
                ["python3", str(ROOT / "skills/blood-anything/scripts/ba.py"),
                 "translate", str(root / "Cargo.toml"), str(target), "--rustc"],
                capture_output=True, timeout=300, check=True,
            )
            data = json.loads((target / "translation.json").read_text())
            blocked = {f["rust"]: f["todo"] for f in data["functions"] if f["todo"]}
            self.assertIn("capture_autoborrow_negative", blocked)
            self.assertIn("captures", blocked["capture_autoborrow_negative"])
            for wanted in ["make_scan", "consume_scan_while", "scan_resume_after_none",
                           "scan_first_only", "collision_two_closures",
                           "make_weighted", "consume_weighted", "capture_relay", "enum_scan"]:
                self.assertNotIn(wanted, blocked, blocked.get(wanted))
            wh, resume, first, coll, weighted, relay, enum_total = vals
            test = target / "scan_test.blood"
            test.write_text(
                "namespace baport\n\n"
                'test "while" { let r: f64 = consume_scan_while()\n'
                f"    assert r == {wh}f64 }}\n"
                'test "resume" { let r: f64 = scan_resume_after_none()\n'
                f"    assert r == {resume}f64 }}\n"
                'test "laziness" { let r: f64 = scan_first_only()\n'
                f"    assert r == {first}f64 }}\n"
                'test "collision" { let r: f64 = collision_two_closures()\n'
                f"    assert r == {coll}f64 }}\n"
                'test "capture cross function" { let r: f64 = consume_weighted()\n'
                f"    assert r == {weighted}f64 }}\n"
                'test "capture same body" { let r: f64 = capture_relay()\n'
                f"    assert r == {relay}f64 }}\n"
                'test "enumerate scan" { let r: f64 = enum_scan()\n'
                f"    assert r == {enum_total}f64 }}\n"
            )
            out = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "db"),
                 str(test)],
                cwd=target, capture_output=True, text=True, timeout=240,
                env=blood_env(),
            )
            self.assertIn("listed=0 picked=7 executed=7 passed=7 failed=0 skipped=0 refused=0", out.stdout + out.stderr)


if __name__ == "__main__":
    unittest.main()

"""Real exponential_moving_average chain end-to-end: vec::IntoIter input,
enumerate+scan with captures, opaque return, cross-function consumption,
error path. Oracle values are rustc-verified bit-exact."""
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

LIB = r"""pub fn exponential_moving_average(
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

pub fn ema_caller() -> f64 {
    let prices = vec![2.0f64, 5.0, 3.0, 8.2, 6.0, 9.0, 10.0];
    let mut total = 0.0;
    if let Ok(it) = exponential_moving_average(prices.into_iter(), 3) {
        for x in it {
            total += x;
        }
    }
    total
}

pub fn ema_error_path() -> f64 {
    let prices = vec![2.0f64, 5.0];
    let mut total = 100.0;
    if let Ok(it) = exponential_moving_average(prices.into_iter(), 0) {
        for x in it {
            total += x;
        }
    }
    total
}

pub fn ema_partial() -> f64 {
    let prices = vec![2.0f64, 5.0, 3.0, 8.2, 6.0, 9.0, 10.0];
    let mut total = 0.0;
    if let Ok(it) = exponential_moving_average(prices.into_iter(), 3) {
        let mut it = it;
        if let Some(x) = it.next() {
            total += x;
        }
        if let Some(x) = it.next() {
            total += x;
        }
        for x in it {
            total += x;
        }
    }
    total
}

pub fn ema_collect() -> f64 {
    let prices = vec![2.0f64, 5.0, 3.0, 8.2, 6.0, 9.0, 10.0];
    let mut total = 0.0;
    if let Ok(it) = exponential_moving_average(prices.into_iter(), 3) {
        let collected: Vec<f64> = it.collect();
        for x in collected {
            total += x;
        }
    }
    total
}
"""

ORACLE_MAIN = (
    LIB.replace("pub fn", "fn")
    + """
fn main() {
    println!("{}", ema_caller().to_bits());
    println!("{}", ema_error_path().to_bits());
    println!("{}", ema_collect().to_bits());
    println!("{}", ema_partial().to_bits());
}
"""
)


def oracle():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "src").mkdir()
        (root / "Cargo.toml").write_text(
            '[package]\nname = "emaor"\nversion = "0.1.0"\nedition = "2021"\n'
        )
        (root / "src" / "main.rs").write_text(ORACLE_MAIN)
        out = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "cargo", "run", "--release", "--quiet"],
            cwd=root, capture_output=True, text=True, timeout=300,
        )
        import struct
        vals = []
        for line in out.stdout.strip().splitlines():
            vals.append(struct.unpack("<d", struct.pack("<Q", int(line.strip())))[0])
        return vals


def installed():
    return shutil.which("rustup") and shutil.which("blood")


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc nightly")
class EmaChain(unittest.TestCase):
    def test_ema_real_chain(self):
        chain, error_path, collect_total, partial = oracle()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                '[package]\nname = "emaprobe"\nversion = "0.1.0"\nedition = "2021"\n'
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
            for wanted in ["ema_caller", "ema_error_path", "ema_collect", "ema_partial"]:
                self.assertNotIn(wanted, blocked, blocked.get(wanted))
            # The real generic body must lower now, not only its instances.
            self.assertNotIn("exponential_moving_average", blocked)
            instances = data.get("instances", [])
            ema_inst = [i for i in instances if "exponential_moving_average" in i.get("rust", "")]
            self.assertTrue(ema_inst)
            self.assertIsNone(ema_inst[0]["todo"])
            test = target / "ema_test.blood"
            test.write_text(
                "namespace baport\n\n"
                'test "ema chain" { let r: f64 = ema_caller()\n'
                f"    assert r == {chain}f64 }}\n"
                'test "ema error path" { let r: f64 = ema_error_path()\n'
                f"    assert r == {error_path}f64 }}\n"
                'test "ema collect" { let r: f64 = ema_collect()\n'
                f"    assert r == {collect_total}f64 }}\n"
                'test "ema partial advance" { let r: f64 = ema_partial()\n'
                f"    assert r == {partial}f64 }}\n"
                'test "ema generic direct" {\n'
                "    let prices: Vec<f64> = [2.0f64, 5.0f64, 3.0f64]\n"
                "    let outcome: std.Result<((Vec<f64>, u64), f64, u64, f64), baport.BaError0> = try exponential_moving_average<Vec<f64>>(move prices, 3)\n"
                "    match outcome {\n"
                "        .Ok(machine) => {\n"
                "            assert machine.0.1 == 0u64\n"
                "            assert machine.2 == 3u64\n"
                "        },\n"
                "        .Err(_) => assert false,\n"
                "    }\n"
                "}\n"
                'test "ema generic error direct" {\n'
                "    let prices: Vec<f64> = [2.0f64, 5.0f64, 3.0f64]\n"
                "    let outcome: std.Result<((Vec<f64>, u64), f64, u64, f64), baport.BaError0> = try exponential_moving_average<Vec<f64>>(move prices, 0)\n"
                "    match outcome {\n"
                "        .Ok(_) => assert false,\n"
                '        .Err(e) => assert e.value == "window_size must be > 0",\n'
                "    }\n"
                "}\n"
            )
            out = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", str(root / "db"),
                 str(test)],
                cwd=target, capture_output=True, text=True, timeout=240,
                env=blood_env(),
            )
            self.assertIn("listed=0 picked=6 executed=6 passed=6 failed=0 skipped=0 refused=0", out.stdout + out.stderr)


if __name__ == "__main__":
    unittest.main()

"""Semantic binding and receiver-effect coverage for the pinned rand lowering."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_quicksort3_rand_range import blood_check, blood_test, translate

EFFECT_PROBE = r'''
use rand::RngExt;
use rand::seq::SliceRandom;

pub fn range_effects() -> u64 {
    let mut log = 0u64;
    let _ = ({ log = log * 10 + 1; rand::rng() })
        .random_range({ log = log * 10 + 2; 0usize..3 });
    log
}

pub fn random_effect() -> u64 {
    let mut log = 0u64;
    let _ = ({ log = log * 10 + 1; rand::rng() }).random::<f32>();
    log
}

pub fn shuffle_effect() -> u64 {
    let mut log = 0u64;
    let mut xs = [0u64, 1, 2, 3];
    xs.shuffle(&mut { log = log * 10 + 4; rand::rng() });
    log
}
'''

UNSUPPORTED_EFFECT_PROBE = r'''
use rand::RngExt;
use std::sync::atomic::{AtomicU64, Ordering};
static EFFECT: AtomicU64 = AtomicU64::new(0);

pub fn unsupported_receiver_effect() -> f32 {
    ({ EFFECT.fetch_add(1, Ordering::SeqCst); rand::rng() }).random::<f32>()
}
'''

HOMONYMOUS_RAND = r'''
pub mod prelude {
    pub struct ThreadRng;
    pub trait SliceRandom {
        fn shuffle(&mut self, rng: &mut ThreadRng);
    }
    impl<T> SliceRandom for [T] {
        fn shuffle(&mut self, _rng: &mut ThreadRng) {}
    }
}
pub use prelude::ThreadRng;

pub fn rng() -> ThreadRng { ThreadRng }
pub fn random<T>() -> T { loop {} }

pub trait RngExt {
    fn random_range(&mut self, range: std::ops::Range<usize>) -> usize;
    fn random<T>(&mut self) -> T;
}
impl RngExt for ThreadRng {
    fn random_range(&mut self, _range: std::ops::Range<usize>) -> usize { 7 }
    fn random<T>(&mut self) -> T { loop {} }
}
'''

HOMONYMOUS_USER = r'''
use rand::RngExt;
use rand::prelude::SliceRandom;

pub fn ctor() {
    let _ = rand::rng();
}
pub fn free_float() -> f64 {
    rand::random::<f64>()
}
pub fn method_range() -> usize {
    let mut rng = rand::rng();
    rng.random_range(0usize..4)
}
pub fn shuffle() {
    let mut rng = rand::rng();
    let mut xs = [0u64, 1, 2];
    xs.shuffle(&mut rng);
}
'''


def write_probe(root, name, source, dependency='rand="=0.10.5"'):
    crate = root / name
    (crate / "src").mkdir(parents=True)
    (crate / "Cargo.toml").write_text(
        f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n'
        f'[dependencies]\n{dependency}\n'
    )
    (crate / "src/lib.rs").write_text(source)
    return crate


def function_todos(report):
    return {item["rust"]: item.get("todo") for item in report["functions"]}


@unittest.skipUnless(shutil.which("blood") and shutil.which("cargo"), "blood/cargo missing")
class RandSemanticBinding(unittest.TestCase):
    def test_receiver_and_rng_effects_match_native_order(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = write_probe(root, "randeff", EFFECT_PROBE)
            out = root / "port"
            report = translate(probe / "Cargo.toml", out)
            todos = function_todos(report)
            for name in ("range_effects", "random_effect", "shuffle_effect"):
                self.assertIsNone(todos[name], todos[name])

            (probe / "src/main.rs").write_text(
                'use randeff::*;\nfn main() {\n'
                '    let a = range_effects();\n'
                '    let b = random_effect();\n'
                '    let c = shuffle_effect();\n'
                '    println!("{a} {b} {c}");\n'
                '}\n'
            )
            built = subprocess.run(
                ["cargo", "build", "--offline", "--quiet"],
                cwd=probe,
                capture_output=True,
                text=True,
                env=dict(os.environ, CARGO_NET_OFFLINE="true"),
                timeout=300,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            native = subprocess.check_output([probe / "target/debug/randeff"], text=True).split()
            self.assertEqual(native, ["12", "1", "4"])

            test = out / "receiver_effects_test.blood"
            test.write_text('''namespace baport

layer ZeroRandom: BaRandom {
    fn next_u32() -> u32 { 0u32 }
}

test "receiver and rng effects preserve Rust evaluation order" {
    provide { ZeroRandom } {
        assert range_effects() == 12u64
        assert random_effect() == 1u64
        assert shuffle_effect() == 4u64
    }
}
''')
            self.assertEqual(blood_check(out, root / "check-db")["diagnostics"], [])
            run = blood_test(out, root / "test-db", test.name)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=1 passed=1", run.stdout)

    def test_unsupported_receiver_effect_is_not_dropped(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = write_probe(root, "badrx", UNSUPPORTED_EFFECT_PROBE)
            out = root / "port"
            report = translate(probe / "Cargo.toml", out)
            todo = function_todos(report)["unsupported_receiver_effect"]
            self.assertIsNotNone(todo)

    def test_unbiased_configuration_is_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = write_probe(
                root,
                "unbiasedprobe",
                EFFECT_PROBE,
                'rand={ version="=0.10.5", features=["unbiased"] }',
            )
            out = root / "port"
            report = translate(probe / "Cargo.toml", out)
            todos = function_todos(report)
            self.assertIsNotNone(todos["range_effects"])
            self.assertIsNotNone(todos["random_effect"])
            self.assertIsNotNone(todos["shuffle_effect"])
            self.assertNotIn("BaRandom", (out / "port.blood").read_text())

    def test_homonymous_rand_crate_is_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fake = root / "randlib"
            (fake / "src").mkdir(parents=True)
            (fake / "Cargo.toml").write_text(
                '[package]\nname="rand"\nversion="0.10.5"\nedition="2021"\n'
            )
            (fake / "src/lib.rs").write_text(HOMONYMOUS_RAND)
            probe = write_probe(
                root,
                "homonymoususer",
                HOMONYMOUS_USER,
                f'rand={{ path="{fake.as_posix()}" }}',
            )
            out = root / "port"
            report = translate(probe / "Cargo.toml", out)
            todos = function_todos(report)
            self.assertIsNone(todos["method_range"], todos["method_range"])
            self.assertNotIn("BaRandom", (out / "port.blood").read_text())

            test = out / "homonymous_test.blood"
            test.write_text('namespace baport\n\ntest "homonymous rand keeps its own implementation" {\n    assert method_range() == 7u64\n}\n')
            self.assertEqual(blood_check(out, root / "check-db")["diagnostics"], [])
            run = blood_test(out, root / "test-db", test.name)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=1 passed=1", run.stdout)


if __name__ == "__main__":
    unittest.main()

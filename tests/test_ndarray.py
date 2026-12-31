"""Compare verified ndarray operations and all seven SVC methods with Rust."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

ROOT = Path(__file__).resolve().parents[1]
RUST = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", ROOT.parent / "clones/Rust"))
CLASSIFIER = RUST / "src/machine_learning/support_vector_classifier.rs"
PREFIX = "machine_learning__support_vector_classifier__SVC_"

TRAPS = """
test "dot length" { let _ = inner(baArrayFill(2, 0.0), baArrayFill(3, 0.0)) }
test "diff length" { let _ = difference(baArrayFill(2, 0.0), baArrayFill(3, 0.0)) }
test "outside row" { let _ = table(2, 3, 2, 0) }
test "outside column" { let _ = table(2, 3, 0, 3) }
test "read outside column" { let _ = read(table(2, 3, 1, 1), 0, 3) }
"""


def prepare(root):
    (root / "Cargo.toml").write_text("""
[package]
name = "ndarray-probe"
version = "0.1.0"
edition = "2024"
[dependencies]
ndarray = "=0.17.2"
""")
    src = root / "src"
    src.mkdir()
    shutil.copy(Path(__file__).with_name("ndarray_probe.rs"), src / "lib.rs")
    shutil.copy(Path(__file__).with_name("ndarray_oracle.rs"), src / "main.rs")
    # Only the Rust test binary exposes the trained coefficients.
    (src / "classifier.rs").write_text(CLASSIFIER.read_text() + """
impl SVC {
    pub fn parameters(&self) -> (&Array1<f64>, f64) {
        (&self.optimum, self.offset)
    }
}
""")


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class Ndarray(unittest.TestCase):
    def run_ok(self, args, cwd):
        run = subprocess.run(args, cwd=cwd, capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr + run.stdout[-1200:])
        return run.stdout

    def translate(self, source, port):
        self.run_ok([*CLI, source, port], port.parent)
        self.run_ok(["blood", "check", "--all-errors"], port)
        report = json.loads((port / "translation.json").read_text())
        return {f["name"]: f["todo"] for f in report["functions"]}

    def native(self, port, name, cases, total, traps=False):
        file = f"{name}_test.blood"
        (port / file).write_text("namespace baport\n" + cases)
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", port.parent / f"{name}.db", file],
            cwd=port, env=dict(os.environ, BLOOD_NO_VERDICT_CACHE="1"), capture_output=True, text=True,
        )
        log = run.stderr + run.stdout
        self.assertEqual(run.returncode == 0, not traps, log)
        failed = total if traps else 0
        self.assertIn(f"executed={total} passed={total - failed} failed={failed} skipped=0 refused=0", log)
        self.assertEqual(log.count("blood trap: assertion_failed"), failed, log)

    @unittest.skipUnless(CLASSIFIER.is_file(), "requires the pinned TheAlgorithms/Rust checkout")
    def test_arrays_and_training(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            prepare(root)
            cargo = ["rustup", "run", TOOLCHAIN, "cargo"]
            self.run_ok([*cargo, "test", "--quiet", "--lib"], root)
            output = self.run_ok([*cargo, "run", "--quiet"], root)
            arrays, svc = output.split("// classifier")
            port = root / "arrays"
            reasons = self.translate(root / "Cargo.toml", port)
            self.assertEqual({name for name, why in reasons.items() if why},
                             {"other_type", "other_rank", "other_storage"})
            self.native(port, "array", arrays, 51)
            self.native(port, "invalid", TRAPS, 5, traps=True)

            port = root / "algorithms"
            reasons = self.translate(RUST / "Cargo.toml", port)
            methods = {name[len(PREFIX):]: why for name, why in reasons.items() if name.startswith(PREFIX)}
            self.assertEqual(methods, dict.fromkeys((
                "new", "kernel_function", "fit", "solve_dual", "calculate_offset", "predict",
                "n_support_vectors",
            )))
            self.native(port, "svc", svc.replace("SVC_", PREFIX), 22)

    def test_path_dependency_is_not_an_intrinsic(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text("""
[package]
name = "probe"
version = "0.1.0"
edition = "2024"
[dependencies]
ndarray = { path = "other" }
""")
            other = root / "other"
            (other / "src").mkdir(parents=True)
            (other / "Cargo.toml").write_text("""
[package]
name = "ndarray"
version = "0.17.2"
edition = "2024"
""")
            (other / "src/lib.rs").write_text("""
pub struct ArrayBase;
impl ArrayBase { pub fn len(&self) -> usize { 42 } }
""")
            (root / "src/lib.rs").write_text("""
pub fn length(x: &ndarray::ArrayBase) -> usize { x.len() }
""")
            port = root / "other-port"
            self.translate(root / "Cargo.toml", port)
            self.assertNotIn("BaArray1F64", (port / "port.blood").read_text())

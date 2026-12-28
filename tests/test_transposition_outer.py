"""Direct differential tests for the real public transposition cipher."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))
REAL_SOURCE = CHECKOUT / "src/ciphers/transposition.rs"

ORACLE = r'''
fn main() {
    println!("namespace baport");
    println!("test \u{22}real public transposition\u{22} {{");
    for (decrypt, msg, key) in [
        (false, "The quick brown fox jumps over the lazy dog", "Archive"),
        (false, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ.,/;'[]{}:|_+=-`~() ", "Tenacious"),
        (false, "WE ARE DISCOVERED. FLEE AT ONCE.", "ZEBRAS"),
        (true, "TKOOL ERJEZ CFSEG QOURY UWMTD HBXVA INPHO", "Archive"),
        (true, "DMVENW ENWFOX BKTCLU FOXGPY CLUDMV GPYHQZ IRAJSA JSBKTH QZIR", "Tenacious"),
        (true, "EVLNA CDTES EAROF ODEEC WIREE", "ZEBRAS"),
        (false, "The quick brown fox jumps over the lazy dog", "Archive Snow"),
        (false, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ.,/;'[]{}:|_+=-`~() ", "Tenacious Drink"),
        (false, "WE ARE DISCOVERED. FLEE AT ONCE.", "ZEBRAS STRIPE"),
        (true, "KEZEUWHAH ORCGRMBIO TLESOUDVP OJFQYTXN", "Archive Snow"),
        (true, "DWOCXLGZSKI VNBUPDYRJHN FTOCVQJBZEW KFYMHASQMEX LGUPIATR", "Tenacious Drink"),
        (true, "CAEEN SOIAE DRLEF WEDRE EVTOC", "ZEBRAS STRIPE"),
        (true, "KEZEUWHAH ORCGRMBIO TLESOUDVP OJFQYTXN", "Archive   Snow"),
    ] {
        let out = transposition(decrypt, msg, key);
        println!("    assert transposition({decrypt}, {msg:?}, {key:?}) == {out:?}");
    }
    println!("}}");
}
'''


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
@unittest.skipUnless(REAL_SOURCE.is_file(), "requires the Rust checkout")
class TranspositionOuter(unittest.TestCase):
    def test_real_transposition_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            real = REAL_SOURCE.read_text()
            real = "\n".join(
                "//" + line[2:] if line.startswith("//!") else line
                for line in real.splitlines()
            )
            fixture = root / "transposition_fixture.rs"
            fixture.write_text(real)
            port = root / "port"
            translated = subprocess.run([*CLI, fixture, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            functions = {item["rust"]: item for item in report["functions"]}
            for name in ["transposition", "encrypt", "decrypt"]:
                self.assertIsNone(functions[name]["todo"], (name, functions[name]["todo"]))

            oracle_source = root / "oracle.rs"
            oracle_source.write_text(real + ORACLE)
            binary = root / "oracle-bin"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True, text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            oracle = subprocess.run([binary], capture_output=True, text=True)
            self.assertEqual(oracle.returncode, 0, oracle.stderr)
            (port / "transposition_test.blood").write_text(oracle.stdout)

            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check.db"), "check", "--json", "--all-errors"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])
            native = subprocess.run(
                ["blood", "--db", str(root / "native.db"), "test", "transposition_test.blood", "--engine", "native"],
                cwd=port, env=env, capture_output=True, text=True,
            )
            output = native.stdout + native.stderr
            self.assertEqual(native.returncode, 0, output[-2500:])
            self.assertIn(
                "ok listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0",
                output,
            )


if __name__ == "__main__":
    unittest.main()

from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

GUIDE = Path(__file__).resolve().parents[1] / "skills/blood-anything/references/idioms.md"


class Idioms(unittest.TestCase):
    @unittest.skipUnless(shutil.which("blood"), "Blood compiler required")
    def test_examples(self):
        blocks = re.findall(r"```blood\n(.*?)\n```", GUIDE.read_text(encoding="utf-8"), re.S)
        self.assertEqual(len(blocks), 3)
        for block in blocks:
            name = block.splitlines()[0].split()[1]
            with self.subTest(name=name), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                (root / "package.blood").write_text(
                    f'Package {{ name: "{name}", version: "0.1.0" }}\n', encoding="utf-8"
                )
                (root / "patterns_tests.blood").write_text(block + "\n", encoding="utf-8")
                result = subprocess.run(
                    ["blood", "test"], cwd=root, capture_output=True, text=True, timeout=90
                )
                output = result.stdout + result.stderr
                self.assertEqual(result.returncode, 0, output)
                self.assertRegex(output, r"\bpassed=1\b")

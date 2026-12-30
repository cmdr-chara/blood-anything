"""Exercise generated native programs from fresh source trees."""

import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from textwrap import dedent
import unittest

BA = Path(__file__).resolve().parents[1] / "skills/blood-anything/scripts/ba.py"


@unittest.skipUnless(shutil.which("blood"), "requires native Blood")
class Conversion(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def source(self, name, contents):
        (self.root / name).write_text(dedent(contents), encoding="utf-8", newline="\n")

    def native(self, assertion):
        for condition, failures in [(assertion, 0), (f"!({assertion})", 1)]:
            (self.root / "out/probe_test.blood").write_text(
                'namespace converted\ntest "check port" { assert ' + condition + ' }\n'
            )
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", self.root / f"test-{failures}.db", "--json"],
                cwd=self.root / "out", capture_output=True, text=True, timeout=120,
                env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            self.assertEqual(run.returncode, failures, run.stdout + run.stderr)
            report = json.loads(run.stdout)
            self.assertEqual(report["executed"], 1)
            self.assertEqual(report["cached"], 0)
            self.assertEqual(report["failed"], failures)
            self.assertEqual(report["passed"], 1 - failures)

    @unittest.skipUnless(shutil.which("ruby") and importlib.util.find_spec("tree_sitter_ruby"),
                         "Ruby and grammar")
    def test_ruby(self):
        self.source("cost.rb", """
            def cost(s, limit)
              n = s.length
              while n < limit
                n += 1
              end
              if n > 3
                "long:" + s
              else
                "short:" + s
              end
            end
            def floor(n)
              n -= 2
              n / 4 + n % 3
            end
            def effect(n)
              puts n
            end
        """)
        info = self.cli("plan", "cost.rb", "--function", "effect")
        self.assertEqual(info["functions"][0]["decision"], "manual")
        self.source("cases", json.dumps([["é🍁", 3], ["x\ny", 0], ["", 4]]))
        opts = ("--types", "str,i64->str", "--cases", "cases")
        self.assertEqual(self.cli("convert", "cost.rb", "cost", "out", *opts)["matched"], 3)
        self.native('port("é🍁", 2) == "short:é🍁"')
        self.source("wrong.blood", 'pub fn port(s: str, n: i64) -> str { "bad" }')
        result = self.cli("convert", "cost.rb", "cost", "bad", *opts, "--port", "wrong.blood",
                          success=False)
        self.assertIn("mismatch", result["error"])
        self.assertFalse((self.root / "bad").exists())
        self.source("cases", "[[-5], [5], [-4], [0]]")
        self.assertEqual(self.cli("convert", "cost.rb", "floor", "numbers", "--cases", "cases")["matched"], 4)

    @unittest.skipUnless(shutil.which("go") and importlib.util.find_spec("tree_sitter_go"),
                         "Go and grammar")
    def test_go(self):
        self.source("cost.go", """
            package rates
            func Cost(s string, a,b int64) int64 {
                s += "!"
                var n int64 = int64(len(s))
                for i := 0; i < 3; i++ { n += a; a-- }
                if n > b { return b }
                return n
            }
            func bad(s []int) int { return len(s) }
        """)
        info = self.cli("plan", "cost.go")
        self.assertEqual([f["decision"] for f in info["functions"]], ["automatic", "manual"])
        self.source("cases", json.dumps([["é🍁", 3, 100], ["", -5, 3], ["abc", 9, 1]]))
        result = self.cli("convert", "cost.go", "Cost", "out", "--cases", "cases")
        self.assertEqual(result["matched"], 3)
        self.native('port("é🍁", 3, 100) == 13')
        self.source("cases", '[[true, 3, 1]]')
        result = self.cli("convert", "cost.go", "Cost", "bad", "--cases", "cases", success=False)
        self.assertIn("case 0", result["error"])

    def cli(self, *args, success=True):
        run = subprocess.run(
            [sys.executable, BA, *args, "--json"],
            cwd=self.root,
            capture_output=True,
            text=True,
            timeout=180,
            env={**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"},
        )
        self.assertEqual(run.returncode, 0 if success else 1, run.stdout + run.stderr)
        return json.loads(run.stdout)

    def compare(self, entry):
        cases = [
            {"args": ["4"], "stdin": "x🍂é"},
            {"args": ["0"], "stdin": "one\ntwo"},
            {"args": ["2"], "stdin": ""},
            {"args": [], "stdin": "$4"},
        ]
        self.source("inputs.json", json.dumps({"cases": cases}))
        result = self.cli("app", "convert", entry, "out", "--cases", "inputs.json")
        self.assertEqual(result, {"status": "PASS", "matched": len(cases)})
        self.assertIn("needs {", (self.root / "out/main.blood").read_text())

    @unittest.skipUnless(importlib.util.find_spec("tree_sitter_python"), "Python grammar")
    def test_python(self):
        self.source(
            "rates.py",
            """
            def charge(stop: int, label: str) -> int:
                amount = len(label)
                for step in range(stop):
                    amount += step
                return amount
        """,
        )
        self.source(
            "invoice.py",
            r"""
            import sys
            from rates import charge as price
            count = int(sys.argv[1]) if len(sys.argv) > 1 else 3
            label = sys.stdin.read()
            if label == "":
                sys.stderr.write("missing label\n")
                sys.exit(7)
            if __name__ == "__main__":
                print(price(count, label))
        """,
        )
        self.compare("invoice.py")

    @unittest.skipUnless(
        shutil.which("node")
        and importlib.util.find_spec("tree_sitter_typescript")
        and importlib.util.find_spec("tree_sitter_javascript"),
        "Node.js and JS/TS grammars",
    )
    def test_javascript_typescript(self):
        major = int(subprocess.check_output(["node", "-p", "process.versions.node.split('.')[0]"]))
        if major < 24:
            self.skipTest("TypeScript tests require Node.js 24+")
        self.source(
            "counter.mts",
            """
            export function measure(text: string, limit: number): number {
                let result = text.length;
                for (let i = 0; i < limit; i++) { result += i; }
                return result;
            }
        """,
        )
        self.source(
            "meter.mjs",
            """
            import { readFileSync } from "node:fs";
            import { measure } from "./counter.mts";
            const count = Number(process.argv[2] ?? "3");
            const input = readFileSync(0, "utf8");
            if (input === "") {
                console.error("no data");
                process.exit(4);
            }
            console.log(measure(input, count));
        """,
        )
        self.compare("meter.mjs")

        self.source(
            "label.mts",
            """
            import { label } from "./words.mjs";
            const key: string = process.argv[2] || "none";
            console.log(label(key));
        """,
        )
        self.source(
            "words.mjs",
            """
            export function label(value) {
                return "key=" + value;
            }
        """,
        )
        self.source("labels.json", '{"cases": [{"args":["💡"]}, {"args":[""]}, {}]}')
        result = self.cli("app", "convert", "label.mts", "ts", "--cases", "labels.json")
        self.assertEqual(result["matched"], 3)

    @unittest.skipUnless(importlib.util.find_spec("tree_sitter_python"), "Python grammar")
    def test_recursive_import(self):
        self.source("main.py", "from lib import count\n")
        self.source("lib.py", "from main import count\n")
        result = self.cli("app", "convert", "main.py", "out", success=False)
        self.assertIn("recursive import", result["error"])
        self.assertFalse((self.root / "out").exists())

    @unittest.skipUnless(importlib.util.find_spec("tree_sitter_python"), "Python grammar")
    def test_streams_and_mutation(self):
        self.source(
            "repeat.py",
            r"""
            import sys
            label = sys.argv[1]
            left = int(sys.argv[2])
            while left > 0:
                sys.stdout.write(label + "$")
                left -= 1
            print("done", file=sys.stderr)
        """,
        )
        self.source(
            "inputs.json",
            json.dumps(
                {
                    "cases": [
                        {"args": ["ø", "2"]},
                        {"args": ["", "0"]},
                        {"args": ["item", "3"]},
                    ]
                }
            ),
        )
        result = self.cli("app", "convert", "repeat.py", "out", "--cases", "inputs.json")
        self.assertEqual(result["matched"], 3)
        before = (self.root / "out/main.blood").read_bytes()
        self.cli("app", "convert", "repeat.py", "out", success=False)
        self.assertEqual(before, (self.root / "out/main.blood").read_bytes())

    @unittest.skipUnless(importlib.util.find_spec("tree_sitter_python"), "Python grammar")
    def test_python_text_newlines(self):
        self.source("lines.py", 'import sys\nprint("é\\nB")\nsys.stderr.write("x\\r\\ny\\n")\n')
        self.source("inputs.json", '{"cases": [{}]}')
        self.assertEqual(self.cli("app", "convert", "lines.py", "out", "--cases", "inputs.json")["matched"], 1)
        executable = self.root / "out" / ("run.exe" if os.name == "nt" else "run")
        expected = subprocess.run([sys.executable, self.root / "lines.py"], capture_output=True, check=True)
        actual = subprocess.run([executable], capture_output=True, check=True)
        self.assertEqual((actual.stdout, actual.stderr), (expected.stdout, expected.stderr))

    @unittest.skipUnless(importlib.util.find_spec("tree_sitter_python"), "Python grammar")
    def test_difference_discards_staging(self):
        self.source("number.py", "import sys\nprint(int(sys.argv[1]))\n")
        self.source("inputs.json", '{"cases": [{"args": ["1"]}, {"args": ["invalid"]}]}')
        result = self.cli(
            "app", "convert", "number.py", "out", "--cases", "inputs.json", success=False
        )
        self.assertIn("case 1: different", result["error"])
        self.assertFalse((self.root / "out").exists())

    @unittest.skipUnless(shutil.which("node") and shutil.which("clang"), "Node.js and Clang")
    def test_wide_integer_session(self):
        self.source(
            "math.c",
            """
            #include <stdint.h>
            int64_t offset(int64_t a, int64_t b) { return a - b; }
        """,
        )
        self.source("offsets.json", "[[-9223372036854775808, 0], [1, 7], [9223372036854775807, 1]]")
        self.cli("convert", "math.c", "offset", "work", "--cases", "offsets.json")
        self.cli("export", "work", "bundle")
        self.source(
            "boundary.mjs",
            """
            import assert from "node:assert/strict";
            import { openSession } from "./bundle/index.mjs";
            const session = openSession();
            const result = session.batch([[1, 3], [-(2n ** 63n), 0], [2n ** 62n, 1]]);
            await session.close();
            assert.deepEqual(await result, [-2, -(2n ** 63n), 2n ** 62n - 1n]);
            await session.close();
        """,
        )
        subprocess.run(["node", "boundary.mjs"], cwd=self.root, check=True, timeout=20)

    @unittest.skipUnless(shutil.which("node") and shutil.which("clang"), "Node.js and Clang")
    def test_c_worker(self):
        self.source(
            "bounds.c",
            """
            #include <stdint.h>
            #include <stdbool.h>
            bool inside(int64_t item, int64_t width) {
                return item >= 0 && item < width;
            }
        """,
        )
        self.source("pairs.json", "[[3, 4], [4, 4], [-1, 2], [0, 1]]")
        info = self.cli("plan", "bounds.c")
        self.assertEqual(info["functions"][0]["decision"], "automatic")
        report = self.cli("convert", "bounds.c", "inside", "work", "--cases", "pairs.json")
        self.assertEqual(report["matched"], 4)
        self.cli("export", "work", "release")
        (self.root / "bounds.c").unlink()
        shutil.rmtree(self.root / "work")
        self.source(
            "check.mjs",
            """
            import assert from "node:assert/strict";
            import { openSession } from "./release/index.mjs";
            const session = openSession();
            try {
                assert.equal(await session.call(42, 41), false);
                assert.equal(await session.call(0, 41), true);
                await assert.rejects(session.call(2), /argument/);
                await assert.rejects(session.call(2n ** 63n, 1), /i64/);
                const rows = Array.from({length: 2000}, (_, i) => [i, 1000]);
                assert.deepEqual(await session.batch(rows), rows.map(([i]) => i < 1000));
            } finally {
                await session.close();
            }
            await assert.rejects(session.call(3, 7), /closed/);
        """,
        )
        subprocess.run(["node", "check.mjs"], cwd=self.root, check=True, timeout=30)

    @unittest.skipUnless(
        shutil.which("bash") and importlib.util.find_spec("tree_sitter_bash"), "Bash and grammar"
    )
    def test_bash(self):
        self.source(
            "limits.sh",
            """
            touch ran
            within_budget() { (( $1 + $2 <= 100 )); }
        """,
        )
        self.source("costs.json", "[[40, 60], [70, 31], [-1, 101]]")
        info = self.cli("plan", "limits.sh", "--function", "within_budget")
        self.assertEqual(info["functions"][0]["decision"], "manual")
        self.assertFalse((self.root / "ran").exists())
        command = (
            "convert",
            "limits.sh",
            "within_budget",
            "audit",
            "--types",
            "i64,i64->bool",
            "--port",
            "budget.blood",
            "--cases",
            "costs.json",
        )
        self.source("budget.blood", "pub fn port(a: i64, b: i64) -> bool { a + b < 100 }")
        self.assertIn("mismatch", self.cli(*command, success=False)["error"])
        self.assertFalse((self.root / "audit").exists())
        self.source("budget.blood", "pub fn port(a: i64, b: i64) -> bool { a + b <= 100 }")
        self.assertEqual(self.cli(*command)["matched"], 3)
        (self.root / "audit" / ("run.exe" if os.name == "nt" else "run")).write_bytes(b"edited")
        self.assertIn("changed", self.cli("export", "audit", "bundle", success=False)["error"])

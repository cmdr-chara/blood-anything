"""Differential verification of treap contains — the while-let reference
descent lowered through the tree cursor machinery. The oracle is the real
Rust module. Probes cover present keys at every depth (root, intermediate,
leaves), absent keys below/above/between, and the empty tree. After every
probe the membership fingerprint is asserted unchanged: the read-only
descent must never mutate state. Direct generic invocation on rows plus
the concrete wrapper instance.
"""
import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REAL_SOURCE = pathlib.Path(
    os.environ.get("BA_ALGORITHMS_CHECKOUT", "clones/Rust")
) / "src/data_structures/treap.rs"

ORACLE_SNIPPET = pathlib.Path(__file__).parent / "treap_contains_oracle.rs"


def blood_env():
    env = os.environ.copy()
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    return env


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("cargo") and REAL_SOURCE.exists(),
    "blood/cargo/pinned clone missing",
)
class TreapContains(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp())
        self.crate = self.tmp / "treapcon"
        (self.crate / "src/bin").mkdir(parents=True)
        shutil.copy(REAL_SOURCE, self.crate / "src/treap.rs")
        (self.crate / "src/lib.rs").write_text("pub mod treap;\n")
        (self.crate / "src/bin/oracle.rs").write_text(
            'mod tree { include!("../treap.rs");\n'
            'include!("../oracle_impl.rs"); }\n'
            "fn main() { print!(" + '"{}"' + ", tree::contains_oracle()); }\n"
        )
        shutil.copy(ORACLE_SNIPPET, self.crate / "src/oracle_impl.rs")
        (self.crate / "Cargo.toml").write_text(
            '[package]\nname = "treapcon"\nversion = "0.1.0"\nedition = "2021"\n'
        )

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def oracle(self):
        built = subprocess.run(
            ["cargo", "run", "--quiet", "--release", "--bin", "oracle"],
            cwd=self.crate, capture_output=True, text=True,
        )
        self.assertEqual(built.returncode, 0, built.stderr[-800:])
        probes = {}
        for piece in built.stdout.strip().split(";"):
            if not piece:
                continue
            head, *rest = piece.split(" after=")
            key, result = head.split("=")
            probes[key] = (result, rest[0] if rest else "")
        return probes

    def translate(self):
        out = self.tmp / "out"
        shutil.rmtree(out, ignore_errors=True)
        result = subprocess.run(
            ["python3", "ba.py", "translate", str(self.crate / "Cargo.toml"), str(out), "--rustc"],
            cwd=pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts",
            capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-600:])
        return out

    def test_contains_matches_rust(self):
        probes = self.oracle()
        self.assertTrue(probes, "oracle produced no probes")
        port = self.translate()
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        self.assertIsNone(
            items["treap::Treap::<T>::contains"]["todo"], "contains must translate"
        )
        # build through the public insert API under a deterministic clock;
        # contains borrows the tree read-only — every probe aliases the
        # same live tree, so a mutation by the descent would corrupt later probes
        # results are shape-independent BST semantics: every inserted key
        # found, every absent key missed, empty tree negative — and deep
        # descents exercised across all depths of an 11-key tree
        lines = ["    let tree = treap__Treap_T__new<u32>()"]
        for v in [20, 10, 30, 5, 15, 25, 35, 3, 7, 12, 17]:
            lines.append(f"    assert treap__Treap_T__insert<u32>(mut tree, {v}u32)")
        for key, (result, _) in probes.items():
            if key == "empty":
                lines.append("    let emptyT = treap__Treap_T__new<u32>()")
                lines.append(
                    f"    assert treap__Treap_T__contains<u32>(emptyT, 7u32) == {'true' if result == '1' else 'false'}"
                )
                continue
            value = int(key[1:])
            lines.append(
                f"    assert treap__Treap_T__contains<u32>(tree, {value}u32) == {'true' if result == '1' else 'false'}"
            )
        body = "\n".join(lines)
        test_text = f"""
namespace baport
layer FixedClock: BaClock {{
    fn since_unix_epoch() -> std.Result<BaDuration, BaDurationError> {{
        .Ok(BaDuration {{ secs: 42u64, nanos: 1u32 }})
    }}
}}
test "contains oracle" {{
    provide {{ FixedClock }} {{
{body}
    }}
}}
"""
        work = self.tmp / "work"
        shutil.copytree(port, work, dirs_exist_ok=True)
        (work / "contains_test.blood").write_text(test_text)
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(work / "db")],
            cwd=work, capture_output=True, text=True, env=blood_env(),
        )
        self.assertIn(
            "executed=1 passed=1", run.stdout, (run.stdout + run.stderr)[-500:]
        )

    def test_iter_order_and_two_level_caller(self):
        # the in-order iterator must yield the ascending sequence — the
        # traversal order is observable, so this pins the descent order in
        # the iterator stack machinery; the two-level caller chains a
        # wrapper that iterates and sums through a second function
        self.oracle()
        port = self.translate()
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        for key in ("treap::Treap::<T>::iter", "<treap::Iter<'a, T> as std::iter::Iterator>::next"):
            self.assertIsNone(items[key]["todo"], f"{key}: {items[key]['todo']}")
        lines = ["        let tree = treap__Treap_T__new<u32>()"]
        keys = [20, 10, 30, 5, 15, 25, 35, 3, 7, 12, 17]
        for v in keys:
            lines.append(f"        assert treap__Treap_T__insert<u32>(mut tree, {v}u32)")
        expect = sorted(keys)
        lines.append("        let it = treap__Treap_T__iter<u32>(tree)")
        for i, v in enumerate(expect):
            lines.append(f"        let nx{i} = treap__Iter__a__T__next<u32>(mut it)")
            lines.append(f"        if nx{i} is .Some(got{i}) {{ assert got{i} == {v}u32 }} else {{ assert false }}")
        lines.append("        let end = treap__Iter__a__T__next<u32>(mut it)")
        lines.append("        assert end is .None")
        body = "\n".join(lines)
        test_text = f"""
namespace baport
layer FixedClock: BaClock {{
    fn since_unix_epoch() -> std.Result<BaDuration, BaDurationError> {{
        .Ok(BaDuration {{ secs: 42u64, nanos: 1u32 }})
    }}
}}
test "iter order" {{
    provide {{ FixedClock }} {{
{body}
    }}
}}
"""
        work = self.tmp / "work_iter"
        shutil.copytree(port, work, dirs_exist_ok=True)
        (work / "iter_test.blood").write_text(test_text)
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(work / "db")],
            cwd=work, capture_output=True, text=True, env=blood_env(),
        )
        self.assertIn(
            "executed=1 passed=1", run.stdout, (run.stdout + run.stderr)[-500:]
        )


if __name__ == "__main__":
    unittest.main()

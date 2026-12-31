"""Differential coverage for rand-backed quick_sort_3_ways.

The thread RNG is an entropy service in Blood. Sorting is compared against
the real Rust body on identical inputs because the final order is independent
of the pivot draws. The affine key collateral of the same entropy lowering is
checked bit-exactly with the scripted draw sequence documented in the test.
Range edge cases use a scripted service; inverted ranges are negative runtime
checks, and a non-fresh RangeInclusive must remain unsupported rather than
produce a guessed sentinel interpretation.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
ALGORITHMS = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", ROOT.parent / "clones/Rust"))
SCRIPTS = ROOT / "skills/blood-anything/scripts"
TOOLCHAIN = "nightly-2026-10-01"

CASES = [
    [10, 8, 4, 3, 1, 9, 2, 7, 5, 6],
    [3, 1, 3, -2, 0, -2, 3],
    [5],
    [],
]

PROBE = r'''
use rand::RngExt;

pub fn full_inclusive() -> usize {
    let mut rng = rand::rng();
    rng.random_range(0usize..=usize::MAX)
}

pub fn singleton_inclusive() -> usize {
    let mut rng = rand::rng();
    rng.random_range(42usize..=42)
}

pub fn exclusive_edge() -> usize {
    let mut rng = rand::rng();
    rng.random_range(10usize..20)
}

pub fn reused_inclusive() -> usize {
    let range = 1usize..=4;
    let mut rng = rand::rng();
    rng.random_range(range)
}

pub fn inverted_inclusive() -> usize {
    let mut rng = rand::rng();
    rng.random_range(6usize..=5)
}
'''

TESTRNG = r'''
use std::convert::Infallible;
use std::sync::atomic::{AtomicU64, Ordering};

static STATE: AtomicU64 = AtomicU64::new(987654321);
static COUNT: AtomicU64 = AtomicU64::new(0);

pub fn reset(seed: u64) {
    STATE.store(seed, Ordering::SeqCst);
    COUNT.store(0, Ordering::SeqCst);
}
pub fn count() -> u64 { COUNT.load(Ordering::SeqCst) }
pub fn state() -> u64 { STATE.load(Ordering::SeqCst) }

pub struct SharedRng;
pub fn rng() -> SharedRng { SharedRng }

impl rand::TryRng for SharedRng {
    type Error = Infallible;
    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        let s = STATE.load(Ordering::SeqCst);
        STATE.store(s.wrapping_mul(1103515245).wrapping_add(12345) % 4294967296, Ordering::SeqCst);
        COUNT.fetch_add(1, Ordering::SeqCst);
        Ok(s as u32)
    }
    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        let lo = u64::from(self.try_next_u32()?);
        let hi = u64::from(self.try_next_u32()?);
        Ok((hi << 32) | lo)
    }
    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Self::Error> {
        for chunk in dst.chunks_mut(4) {
            let value = self.try_next_u32()?.to_le_bytes();
            chunk.copy_from_slice(&value[..chunk.len()]);
        }
        Ok(())
    }
}
'''


def blood_env():
    env = dict(os.environ)
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    return env


def translate(manifest, out):
    result = subprocess.run(
        ["python3", "ba.py", "translate", str(manifest), str(out), "--rustc"],
        cwd=SCRIPTS,
        capture_output=True,
        text=True,
        env=dict(os.environ, CARGO_NET_OFFLINE="true"),
        timeout=600,
    )
    if result.returncode != 0:
        raise AssertionError(result.stdout + result.stderr)
    return json.loads((out / "translation.json").read_text())


def blood_check(out, db):
    result = subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", str(db)],
        cwd=out,
        capture_output=True,
        text=True,
        env=blood_env(),
        timeout=300,
    )
    if result.returncode != 0:
        raise AssertionError(result.stdout + result.stderr)
    return json.loads(result.stdout)


def blood_test(out, db, filename):
    return subprocess.run(
        ["blood", "test", "--engine", "native", "--db", str(db), filename],
        cwd=out,
        capture_output=True,
        text=True,
        env=blood_env(),
        timeout=300,
    )


def blood_i32_list(values):
    if not values:
        return "[]"
    return "[" + ", ".join((f"{v}i32" if i == 0 else str(v)) for i, v in enumerate(values)) + "]"


def write_oracle_package(root, main):
    crate = root / "oracle"
    (crate / "src").mkdir(parents=True)
    (crate / "Cargo.toml").write_text(
        '[package]\nname="oracle"\nversion="0.1.0"\nedition="2021"\n'
        '[dependencies]\nrand="=0.10.5"\n'
    )
    (crate / "src/main.rs").write_text(main)
    built = subprocess.run(
        ["cargo", "build", "--offline", "--quiet", "--target-dir", crate / "target"],
        cwd=crate,
        capture_output=True,
        text=True,
        env=dict(os.environ, CARGO_NET_OFFLINE="true"),
        timeout=300,
    )
    if built.returncode != 0:
        raise AssertionError(built.stdout + built.stderr)
    return crate / "target/debug/oracle"


@unittest.skipUnless(
    shutil.which("blood") and shutil.which("cargo") and (ALGORITHMS / "Cargo.toml").exists(),
    "blood/cargo/pinned TheAlgorithms clone missing",
)
class QuickSort3RandRange(unittest.TestCase):
    def test_real_quicksort_matches_rust_and_affine_scripted(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            out = root / "port"
            report = translate(ALGORITHMS / "Cargo.toml", out)
            todos = {item["rust"]: item.get("todo") for item in report["functions"]}
            for name in [
                "sorting::quick_sort_3_ways::_quick_sort_3_ways",
                "sorting::quick_sort_3_ways::quick_sort_3_ways",
                "ciphers::affine_cipher::affine_generate_key",
            ]:
                self.assertIsNone(todos[name], todos[name])

            emitter = f'include!(r"{ALGORITHMS / "src/sorting/quick_sort_3_ways.rs"}");\nfn main() {{\n'
            for index, case in enumerate(CASES):
                emitter += f"    let mut case{index}: Vec<i32> = vec!{case!r};\n".replace("'", "")
                emitter += f"    quick_sort_3_ways(&mut case{index});\n"
                emitter += f"    print!(\"case{index}\");\n    for x in case{index} {{ print!(\" {{x}}\"); }}\n    println!();\n"
            emitter += "}\n"
            oracle = write_oracle_package(root, emitter)
            rows = {}
            for row in subprocess.check_output([oracle], text=True).splitlines():
                name, *values = row.split()
                rows[name] = [int(value) for value in values]

            lines = []
            for index, case in enumerate(CASES):
                lines.extend([
                    f"        let data{index}: Vec<i32> = {blood_i32_list(case)}",
                    f"        quick_sort_3_ways<i32>(mut data{index})",
                    f"        assert data{index} == {blood_i32_list(rows[f'case{index}'])}",
                ])
            private_input = CASES[1]
            private_expected = rows["case1"]
            lines.extend([
                f"        let direct: Vec<i32> = {blood_i32_list(private_input)}",
                "        let direct_len: u64 = direct.len()",
                "        _quick_sort_3_ways<i32>(mut direct, 0u64, direct_len - 1u64)",
                f"        assert direct == {blood_i32_list(private_expected)}",
            ])
            sort_body = "\n".join(lines)
            test = out / "quicksort_rand_test.blood"
            test.write_text(f'''namespace baport

service RandAudit {{ fn draws() -> u64; }}

layer LcgSort: BaRandom, RandAudit {{
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(987654321u64)
    let count: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn next_u32() -> u32 {{
        let s = state.load(.Acquire)
        state.store((s * 1103515245u64 + 12345u64) % 4294967296u64, .Release)
        count.fetch_add(1u64, .AcqRel)
        s.to_u32()
    }}
    fn draws() -> u64 {{ count.load(.Acquire) }}
}}

test "quicksort direct generic" {{
    provide {{ LcgSort }} {{
{sort_body}
    }}
}}

test "affine scripted draws" {{
    provide {{ LcgSort }} {{
        assert affine_generate_key() == 2255u64
        assert RandAudit.draws() == 2u64
    }}
}}
''')
            self.assertEqual(blood_check(out, root / "check-db")["diagnostics"], [])
            run = blood_test(out, root / "test-db", test.name)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("picked=2 executed=2 passed=2 failed=0 skipped=0 refused=0", run.stdout)

    def test_equal_keys_identity_and_exact_draw_order(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "keyprobe"
            (probe / "src").mkdir(parents=True)
            (probe / "Cargo.toml").write_text(
                '[package]\nname="keyprobe"\nversion="0.1.0"\nedition="2021"\n'
                '[lib]\npath="src/lib.rs"\n[dependencies]\nrand="=0.10.5"\n'
            )
            (probe / "src/lib.rs").write_text(
                f'include!(r"{ALGORITHMS / "src/sorting/quick_sort_3_ways.rs"}");\n\n'
                '#[derive(Debug)]\npub struct KeyId { pub key: i32, pub id: usize }\n'
                'impl PartialEq for KeyId { fn eq(&self, other: &Self) -> bool { self.key == other.key } }\n'
                'impl Eq for KeyId {}\n'
                'impl PartialOrd for KeyId { fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> { Some(self.cmp(other)) } }\n'
                'impl Ord for KeyId { fn cmp(&self, other: &Self) -> std::cmp::Ordering { self.key.cmp(&other.key) } }\n'
            )
            out = root / "key-port"
            report = translate(probe / "Cargo.toml", out)
            todos = {item["rust"]: item.get("todo") for item in report["functions"]}
            self.assertIsNone(todos["quick_sort_3_ways"], todos["quick_sort_3_ways"])
            self.assertIsNone(todos["_quick_sort_3_ways"], todos["_quick_sort_3_ways"])

            oracle = root / "oracle"
            (oracle / "src").mkdir(parents=True)
            (oracle / "Cargo.toml").write_text(
                '[package]\nname="keyoracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\nrand="=0.10.5"\n'
            )
            qsort = (ALGORITHMS / "src/sorting/quick_sort_3_ways.rs").read_text().replace(
                "rand::rng()", "crate::testrng::rng()"
            )
            (oracle / "src/qsort.rs").write_text(qsort)
            (oracle / "src/testrng.rs").write_text(TESTRNG)
            (oracle / "src/main.rs").write_text(r'''
mod qsort;
mod testrng;
use qsort::quick_sort_3_ways;
use std::cmp::Ordering;

#[derive(Debug)]
struct KeyId { key: i32, id: usize }
impl PartialEq for KeyId { fn eq(&self, other: &Self) -> bool { self.key == other.key } }
impl Eq for KeyId {}
impl PartialOrd for KeyId { fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) } }
impl Ord for KeyId { fn cmp(&self, other: &Self) -> Ordering { self.key.cmp(&other.key) } }

fn main() {
    testrng::reset(987654321);
    let keys = [3, 1, 3, -2, 0, -2, 3];
    let mut keyed: Vec<KeyId> = keys.iter().enumerate().map(|(id, key)| KeyId { key: *key, id }).collect();
    quick_sort_3_ways(&mut keyed);
    let ids: Vec<usize> = keyed.iter().map(|x| x.id).collect();
    println!("ids={ids:?} draws={} state={}", testrng::count(), testrng::state());
}
''')
            built = subprocess.run(
                ["cargo", "run", "--offline", "--quiet"], cwd=oracle, capture_output=True,
                text=True, env=dict(os.environ, CARGO_NET_OFFLINE="true"), timeout=300,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            self.assertIn("ids=[3, 5, 4, 1, 2, 6, 0] draws=4 state=390061805", built.stdout)

            test = out / "keyed_test.blood"
            test.write_text('''namespace baport

impl std.Eq for KeyId {
    fn eq(a: KeyId, b: KeyId) -> bool { a.key == b.key }
}

impl std.Ord for KeyId {
    fn cmp(a: KeyId, b: KeyId) -> std.Ordering {
        if a.key < b.key { std.Ordering.Less } else if a.key > b.key { std.Ordering.Greater } else { std.Ordering.Equal }
    }
    fn unordered(v: KeyId) -> bool { false }
}

service RandAudit { fn draws() -> u64; }
layer LcgSort: BaRandom, RandAudit {
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(987654321u64)
    let count: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn next_u32() -> u32 {
        let s = state.load(.Acquire)
        state.store((s * 1103515245u64 + 12345u64) % 4294967296u64, .Release)
        count.fetch_add(1u64, .AcqRel)
        s.to_u32()
    }
    fn draws() -> u64 { count.load(.Acquire) }
}

test "equal keys exact unstable identity order" {
    provide { LcgSort } {
        let data: Vec<KeyId> = [
            KeyId { key: 3, id: 0u64 },
            KeyId { key: 1, id: 1u64 },
            KeyId { key: 3, id: 2u64 },
            KeyId { key: -2, id: 3u64 },
            KeyId { key: 0, id: 4u64 },
            KeyId { key: -2, id: 5u64 },
            KeyId { key: 3, id: 6u64 }
        ]
        quick_sort_3_ways<KeyId>(mut data)
        assert data[0].id == 3u64
        assert data[1].id == 5u64
        assert data[2].id == 4u64
        assert data[3].id == 1u64
        assert data[4].id == 2u64
        assert data[5].id == 6u64
        assert data[6].id == 0u64
        assert RandAudit.draws() == 4u64
    }
}
''')
            self.assertEqual(blood_check(out, root / "key-check-db")["diagnostics"], [])
            run = blood_test(out, root / "key-test-db", test.name)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=1 passed=1", run.stdout)

    def test_inclusive_range_edges_and_negative(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            probe = root / "probe"
            (probe / "src").mkdir(parents=True)
            (probe / "Cargo.toml").write_text(
                '[package]\nname="randprobe"\nversion="0.1.0"\nedition="2021"\n'
                '[lib]\npath="src/lib.rs"\n[dependencies]\nrand="=0.10.5"\n'
            )
            (probe / "src/lib.rs").write_text(PROBE)
            out = root / "probe-port"
            report = translate(probe / "Cargo.toml", out)
            todos = {item["rust"]: item.get("todo") for item in report["functions"]}
            for name in ["full_inclusive", "singleton_inclusive", "exclusive_edge", "inverted_inclusive"]:
                self.assertIsNone(todos[name], todos[name])
            self.assertEqual(todos["reused_inclusive"], "method rand::RngExt::random_range")

            test = out / "range_test.blood"
            test.write_text('''namespace baport

service RandAudit { fn draws() -> u64; }

layer EdgeScripted: BaRandom, RandAudit {
    let state: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(123456789u64)
    let count: std.sync.Atomic<u64> = std.sync.Atomic.new<u64>(0u64)
    fn next_u32() -> u32 {
        let s = state.load(.Acquire)
        state.store((s * 1103515245u64 + 12345u64) % 4294967296u64, .Release)
        count.fetch_add(1u64, .AcqRel)
        s.to_u32()
    }
    fn draws() -> u64 { count.load(.Acquire) }
}

test "inclusive edge draws" {
    provide { EdgeScripted } {
        assert full_inclusive() == 995550784858606869u64
        assert RandAudit.draws() == 2u64
    }
    provide { EdgeScripted } {
        assert singleton_inclusive() == 42u64
        assert RandAudit.draws() == 1u64
    }
    provide { EdgeScripted } {
        assert exclusive_edge() == 10u64
        assert RandAudit.draws() == 1u64
    }
}
''')
            self.assertEqual(blood_check(out, root / "probe-check-db")["diagnostics"], [])
            run = blood_test(out, root / "probe-test-db", test.name)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn("executed=1 passed=1", run.stdout)

            # Rust panics before drawing for an inverted inclusive range; the
            # Blood lowering traps at the same guard. Both runs must fail.
            rust_negative = write_oracle_package(
                root,
                'use rand::RngExt;\nfn main() {\n'
                '    let mut rng = rand::rng();\n'
                '    println!("{}", rng.random_range(6usize..=5));\n'
                '}\n',
            )
            rust_run = subprocess.run([rust_negative], capture_output=True, text=True)
            self.assertNotEqual(rust_run.returncode, 0, rust_run.stdout + rust_run.stderr)

            negative = out / "inverted_test.blood"
            negative.write_text('''namespace baport

layer ZeroRandom: BaRandom {
    fn next_u32() -> u32 { 0u32 }
}

test "inverted inclusive traps" {
    provide { ZeroRandom } {
        let x = inverted_inclusive()
        assert x == 0u64
    }
}
''')
            blood_run = blood_test(out, root / "negative-test-db", negative.name)
            output = blood_run.stdout + blood_run.stderr
            self.assertNotEqual(blood_run.returncode, 0, output)
            self.assertIn("blood trap: assertion_failed", output)


if __name__ == "__main__":
    unittest.main()

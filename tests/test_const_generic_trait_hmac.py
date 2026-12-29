"""Const-generic trait witnesses and the TheAlgorithms HMAC shape."""

import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest


HMAC_SOURCE = r'''
pub trait Hasher<const DIGEST_BYTES: usize> {
    /// Return a new instance with default parameters.
    fn new_default() -> Self;

    /// Add new data.
    fn update(&mut self, data: &[u8]);

    /// Returns the hash of current data. If necessary does finalization work
    /// on the instance, thus it may no longer make sense to call `update`
    /// after calling this.
    fn get_hash(&mut self) -> [u8; DIGEST_BYTES];
}

/// HMAC based on RFC 2104, applicable to many cryptographic hash functions.
pub struct HMAC<const KEY_BYTES: usize, const DIGEST_BYTES: usize, H: Hasher<DIGEST_BYTES>> {
    pub inner_internal_state: H,
    pub outer_internal_state: H,
}

impl<const KEY_BYTES: usize, const DIGEST_BYTES: usize, H: Hasher<DIGEST_BYTES>>
    HMAC<KEY_BYTES, DIGEST_BYTES, H>
{
    pub fn new_default() -> Self {
        HMAC {
            inner_internal_state: H::new_default(),
            outer_internal_state: H::new_default(),
        }
    }

    /// Note that `key` must be no longer than `KEY_BYTES`. According to the
    /// RFC, if it is so, you should replace it with its hash. We do not do
    /// this automatically due to fear of `DIGEST_BYTES` not being the same as
    /// `KEY_BYTES` or even being longer than it.
    pub fn add_key(&mut self, key: &[u8]) -> Result<(), &'static str> {
        match key.len().cmp(&KEY_BYTES) {
            std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {
                let mut tmp_key = [0u8; KEY_BYTES];
                for (d, s) in tmp_key.iter_mut().zip(key.iter()) {
                    *d = *s;
                }
                // key XOR 0x363636… is the inner key
                for b in tmp_key.iter_mut() {
                    *b ^= 0x36;
                }
                self.inner_internal_state.update(&tmp_key);
                // key XOR 0x5c5c5c… is the outer key; the key is already
                // XORed with 0x36, so XOR with 0x6a to get the net 0x5c.
                for b in tmp_key.iter_mut() {
                    *b ^= 0x6a;
                }
                self.outer_internal_state.update(&tmp_key);
                Ok(())
            }
            _ => Err("Key is longer than `KEY_BYTES`."),
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        self.inner_internal_state.update(data);
    }

    pub fn finalize(&mut self) -> [u8; DIGEST_BYTES] {
        self.outer_internal_state
            .update(&self.inner_internal_state.get_hash());
        self.outer_internal_state.get_hash()
    }
}
'''

PROBE = HMAC_SOURCE + r'''

pub struct SumHasher {
    pub sum: u64,
}

// Deliberately use a different const-parameter name from the trait: witness
// instantiation must follow rustc's parameter position, not the spelling.
impl<const D: usize> Hasher<D> for SumHasher {
    fn new_default() -> Self {
        SumHasher { sum: 0 }
    }

    fn update(&mut self, data: &[u8]) {
        for b in data {
            self.sum = self.sum.wrapping_mul(31).wrapping_add(*b as u64);
        }
    }

    fn get_hash(&mut self) -> [u8; D] {
        [self.sum as u8; D]
    }
}

pub fn probe_hmac(key: &[u8], data: &[u8]) -> [u8; 4] {
    let mut h: HMAC<8, 4, SumHasher> = HMAC::new_default();
    h.add_key(key).unwrap();
    h.update(data);
    h.finalize()
}

pub fn probe_long_key() -> bool {
    let mut h: HMAC<8, 4, SumHasher> = HMAC::new_default();
    h.add_key(b"012345678").is_err()
}

pub fn probe_exact_key(data: &[u8]) -> [u8; 4] {
    let mut h: HMAC<8, 4, SumHasher> = HMAC::new_default();
    h.add_key(b"12345678").unwrap();
    h.update(data);
    h.finalize()
}
'''

ORACLE = r'''
include!("crate/src/lib.rs");
fn print4(label: &str, x: [u8; 4]) {
    println!("{}:{}:{}:{}:{}", label, x[0], x[1], x[2], x[3]);
}
fn main() {
    print4("abc", probe_hmac(b"key", b"abc"));
    print4("empty", probe_hmac(b"", b""));
    print4("exact", probe_exact_key(b"abc"));
    print4("longdata", probe_hmac(b"k", b"The quick brown fox"));
    println!("longkey:{}", probe_long_key());
}
'''

MULTI_DIGEST = r'''
pub fn probe_hmac8(key: &[u8], data: &[u8]) -> [u8; 8] {
    let mut h: HMAC<8, 8, SumHasher> = HMAC::new_default();
    h.add_key(key).unwrap();
    h.update(data);
    h.finalize()
}

pub fn probe_both(data: &[u8]) -> ([u8; 4], [u8; 8]) {
    (probe_hmac(b"key", data), probe_hmac8(b"key", data))
}
'''


def blood_env():
    env = dict(os.environ)
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    clang = pathlib.Path(
        os.environ.get(
            "BLOOD_CC",
            os.path.expanduser(
                "~/Android/Sdk/ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin/clang-19"
            ),
        )
    )
    if clang.exists():
        env["BLOOD_CC"] = str(clang)
    return env


def write_crate(root, source):
    crate = root / "crate"
    (crate / "src").mkdir(parents=True)
    (crate / "Cargo.toml").write_text(
        '[package]\nname = "hmacconst"\nversion = "0.1.0"\nedition = "2021"\n'
    )
    (crate / "src/lib.rs").write_text(source)
    return crate


def translate(root, crate):
    out = root / "out"
    scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
    translated = subprocess.run(
        ["python3", "ba.py", "translate", str(crate / "Cargo.toml"), str(out), "--rustc"],
        cwd=scripts, capture_output=True, text=True,
    )
    if translated.returncode != 0:
        raise AssertionError(translated.stderr[-1000:])
    return out, json.loads((out / "translation.json").read_text())


def check_clean(root, out):
    checked = subprocess.run(
        ["blood", "check", "--json", "--all-errors", "--db", str(root / "check-db")],
        cwd=out, capture_output=True, text=True, env=blood_env(),
    )
    if checked.returncode != 0:
        raise AssertionError(checked.stderr[-1000:])
    return json.loads(checked.stdout)


@unittest.skipUnless(shutil.which("blood") and shutil.which("rustup"), "blood/rustup missing")
class ConstGenericTraitHmac(unittest.TestCase):
    def test_hmac_witness_runtime_and_negative_overlap(self):
        root = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root, True)
        crate = write_crate(root, PROBE)
        oracle_src = root / "oracle.rs"
        oracle_src.write_text(ORACLE)
        built = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "--edition=2021",
             str(oracle_src), "-o", str(root / "oracle")],
            capture_output=True, text=True,
        )
        self.assertEqual(built.returncode, 0, built.stderr[-500:])
        oracle = subprocess.run([str(root / "oracle")], capture_output=True, text=True).stdout
        rows = dict(line.split(":", 1) for line in oracle.strip().splitlines())
        self.assertEqual(rows["longkey"], "true")

        out, report = translate(root, crate)
        self.assertEqual(report["blocked"], 0)
        text = (out / "port.blood").read_text()
        self.assertIn("pub trait BaTrait_Hasher<DIGEST_BYTES>", text)
        self.assertIn("impl BaTrait_Hasher<BaConst_usize_4> for SumHasher", text)
        self.assertIn("H: BaTrait_Hasher<DIGEST_BYTES>", text)
        self.assertEqual(check_clean(root, out)["diagnostics"], [])

        def array_assert(fn_call, row):
            values = rows[row].split(":")
            return (
                f"    let {row} = {fn_call}\n"
                f"    assert {row}[0] == {values[0]}u8 && {row}[1] == {values[1]}u8\n"
                f"    assert {row}[2] == {values[2]}u8 && {row}[3] == {values[3]}u8"
            )

        test = "\n".join([
            'namespace baport',
            'test "const-generic HMAC witness" {',
            array_assert('probe_hmac([107u8, 101u8, 121u8], [97u8, 98u8, 99u8])', "abc"),
            array_assert('probe_hmac([], [])', "empty"),
            array_assert('probe_exact_key([97u8, 98u8, 99u8])', "exact"),
            array_assert('probe_hmac([107u8], [84u8, 104u8, 101u8, 32u8, 113u8, 117u8, 105u8, 99u8, 107u8, 32u8, 98u8, 114u8, 111u8, 119u8, 110u8, 32u8, 102u8, 111u8, 120u8])', "longdata"),
            '    assert probe_long_key()',
            '    let direct: HMAC<BaConst_usize_8, BaConst_usize_4, SumHasher> = HMAC_KEY_BYTES__DIGEST_BYTES__H__new_default<BaConst_usize_8, BaConst_usize_4, SumHasher>()',
            '    assert match (try HMAC_KEY_BYTES__DIGEST_BYTES__H__add_key<BaConst_usize_8, BaConst_usize_4, SumHasher>(mut direct, [107u8, 101u8, 121u8])) { .Ok(_) => true, .Err(_) => false }',
            '    HMAC_KEY_BYTES__DIGEST_BYTES__H__update<BaConst_usize_8, BaConst_usize_4, SumHasher>(mut direct, [97u8, 98u8, 99u8])',
            '    let direct_out = HMAC_KEY_BYTES__DIGEST_BYTES__H__finalize<BaConst_usize_8, BaConst_usize_4, SumHasher>(mut direct)',
            '    assert direct_out.len() == 4',
            f'    assert direct_out[0] == {rows["abc"].split(":")[0]}u8 && direct_out[3] == {rows["abc"].split(":")[3]}u8',
            '}',
        ])
        (out / "hmac_test.blood").write_text(test)
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(root / "test-db"), "hmac_test.blood"],
            cwd=out, capture_output=True, text=True, env=blood_env(),
        )
        self.assertIn("executed=1 passed=1", run.stdout, (run.stdout + run.stderr)[-800:])

        # Blood 0.0.23 cannot distinguish two impls for one Self solely by
        # the trait's const argument. The translator must conservatively block
        # such callers instead of emitting overlapping impls.
        negative_root = root / "negative"
        negative_root.mkdir()
        negative_crate = write_crate(negative_root, PROBE + "\n" + MULTI_DIGEST)
        negative_out, negative_report = translate(negative_root, negative_crate)
        items = {item["rust"]: item for item in negative_report["functions"]}
        self.assertEqual(items["probe_hmac"]["todo"], "overlapping const trait witness")
        self.assertEqual(items["probe_hmac8"]["todo"], "overlapping const trait witness")
        self.assertIsNotNone(items["probe_both"]["todo"])
        negative_text = (negative_out / "port.blood").read_text()
        self.assertNotIn("impl BaTrait_Hasher<BaConst_usize_4> for SumHasher", negative_text)
        self.assertNotIn("impl BaTrait_Hasher<BaConst_usize_8> for SumHasher", negative_text)
        self.assertEqual(check_clean(negative_root, negative_out)["diagnostics"], [])

        # If the selected implementation body cannot supply every witness row,
        # concrete callers are blocked before rendering rather than leaving a
        # missing impl for the checker.
        bad_root = root / "badimpl"
        bad_root.mkdir()
        bad_source = PROBE.replace(
            """        for b in data {
            self.sum = self.sum.wrapping_mul(31).wrapping_add(*b as u64);
        }
    }
""",
            """        for b in data {
            self.sum = self.sum.wrapping_mul(31).wrapping_add(*b as u64);
        }
        unsafe {
            let p = std::ptr::null::<u8>();
            self.sum = self.sum.wrapping_add(p.read() as u64);
        }
    }
""",
            1,
        )
        self.assertNotEqual(bad_source, PROBE)
        bad_crate = write_crate(bad_root, bad_source)
        bad_out, bad_report = translate(bad_root, bad_crate)
        bad_items = {item["rust"]: item for item in bad_report["functions"]}
        self.assertEqual(bad_items["probe_hmac"]["todo"], "concrete trait witness")
        self.assertEqual(bad_items["probe_exact_key"]["todo"], "concrete trait witness")
        self.assertNotIn(
            "impl BaTrait_Hasher<BaConst_usize_4> for SumHasher",
            (bad_out / "port.blood").read_text(),
        )
        self.assertEqual(check_clean(bad_root, bad_out)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()

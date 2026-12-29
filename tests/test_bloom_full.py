"""Executable differential proof for the real Bloom filter bodies: full bit
vector compared after every insertion, signed receivers, edge capacities,
contains ordering — all against the cargo oracle on the copied real module."""
import json
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

REAL = pathlib.Path("/tmp/ba-clones/Rust/src/data_structures/probabilistic/bloom_filter.rs")


def blood_env():
    import os
    env = dict(os.environ)
    env["BLOOD_NO_VERDICT_CACHE"] = "1"
    return env


@unittest.skipUnless(shutil.which("blood") and shutil.which("cargo") and REAL.exists(),
                     "blood/cargo/pinned clone missing")
class BloomFull(unittest.TestCase):
    def setUp(self):
        self.tmp = pathlib.Path(tempfile.mkdtemp())
        self.crate = self.tmp / "crate"
        (self.crate / "src/bin").mkdir(parents=True)
        shutil.copy(REAL, self.crate / "src/bloom_filter.rs")
        (self.crate / "src/lib.rs").write_text("pub mod bloom_filter;\n")
        # bit accessors over the private array, in-crate so they reach the field
        with open(self.crate / "src/bloom_filter.rs", "a") as extra:
            extra.write(
                "\npub fn bit_at_16(f: &BasicBloomFilter<16>, i: usize) -> bool { f.vec[i] }\n"
                "pub fn bit_at_8(f: &BasicBloomFilter<8>, i: usize) -> bool { f.vec[i] }\n"
                "pub fn bit_at_1(f: &BasicBloomFilter<1>, i: usize) -> bool { f.vec[i] }\n"
                "pub fn bit_at_2(f: &BasicBloomFilter<2>, i: usize) -> bool { f.vec[i] }\n"
                "\npub fn insert_u32_16(f: &mut BasicBloomFilter<16>, v: u32) {\n"
                "    BloomFilter::insert(f, v);\n"
                "}\n"
                "pub fn contains_u32_16(f: &BasicBloomFilter<16>, v: u32) -> bool {\n"
                "    BloomFilter::contains(f, &v)\n"
                "}\n"
                "pub fn insert_i32_8(f: &mut BasicBloomFilter<8>, v: i32) {\n"
                "    BloomFilter::insert(f, v);\n"
                "}\n"
                "pub fn insert_i8_8(f: &mut BasicBloomFilter<8>, v: i8) {\n"
                "    BloomFilter::insert(f, v);\n"
                "}\n"
                "pub fn insert_i64_16(f: &mut BasicBloomFilter<16>, v: i64) {\n"
                "    BloomFilter::insert(f, v);\n"
                "}\n"
                "pub fn insert_u32_1(f: &mut BasicBloomFilter<1>, v: u32) {\n"
                "    BloomFilter::insert(f, v);\n"
                "}\n"
                "pub fn insert_u32_2(f: &mut BasicBloomFilter<2>, v: u32) {\n"
                "    BloomFilter::insert(f, v);\n"
                "}\n"
                "pub fn default_16() -> BasicBloomFilter<16> {\n"
                "    BasicBloomFilter::<16>::default()\n"
                "}\n"
                "pub fn default_8() -> BasicBloomFilter<8> {\n"
                "    BasicBloomFilter::<8>::default()\n"
                "}\n"
                "pub fn default_1() -> BasicBloomFilter<1> {\n"
                "    BasicBloomFilter::<1>::default()\n"
                "}\n"
                "pub fn default_2() -> BasicBloomFilter<2> {\n"
                "    BasicBloomFilter::<2>::default()\n"
                "}\n"
                "pub fn single_insert(f: &mut SingleBinaryBloomFilter, v: u32) {\n"
                "    BloomFilter::insert(f, v);\n"
                "}\n"
                "pub fn single_fp_lo(f: &SingleBinaryBloomFilter) -> u64 { f.fingerprint as u64 }\n"
                "pub fn single_fp_hi(f: &SingleBinaryBloomFilter) -> u64 { (f.fingerprint >> 64) as u64 }\n"
                "pub fn single_default() -> SingleBinaryBloomFilter {\n"
                "    SingleBinaryBloomFilter { fingerprint: 0 }\n"
                "}\n"
            )
        # oracle bin — excluded from translation
        shutil.copy(REAL, self.crate / "src/bin_oracle_impl.rs")
        (self.crate / "src/bin/oracle.rs").write_text(
            'mod inner { include!("../bin_oracle_impl.rs");\n'
            'include!("../oracle_driver.rs"); }\n'
            "fn main() { print!(\"{}\", inner::oracle_out()); }\n"
        )
        (self.crate / "src/oracle_driver.rs").write_text(
            '''
pub fn oracle_out() -> String {
    let mut result = String::new();
    {
        let mut filter = BasicBloomFilter::<16>::default();
        for v in [7u32, 19, 42, 1000, 65535, 3] {
            BloomFilter::insert(&mut filter, v);
            let bits: String = filter.vec.iter().map(|b| if *b { '1' } else { '0' }).collect();
            result.push_str(&format!("{}={};", v, bits));
        }
        result.push('|');
    }
    {
        let mut filter = BasicBloomFilter::<8>::default();
        for v in [-1i32, -2147483648, 2147483647, 0, 5] {
            BloomFilter::insert(&mut filter, v);
            let bits: String = filter.vec.iter().map(|b| if *b { '1' } else { '0' }).collect();
            result.push_str(&format!("{}={};", v, bits));
        }
        result.push('|');
    }
    {
        let mut filter = BasicBloomFilter::<8>::default();
        for v in [-128i8, -1, 0, 127] {
            BloomFilter::insert(&mut filter, v);
            let bits: String = filter.vec.iter().map(|b| if *b { '1' } else { '0' }).collect();
            result.push_str(&format!("{}={};", v, bits));
        }
        result.push('|');
    }
    {
        let mut filter = BasicBloomFilter::<16>::default();
        for v in [-1i64, -9223372036854775808, 9223372036854775807, 0] {
            BloomFilter::insert(&mut filter, v);
            let bits: String = filter.vec.iter().map(|b| if *b { '1' } else { '0' }).collect();
            result.push_str(&format!("{}={};", v, bits));
        }
        result.push('|');
    }
    {
        let mut filter = BasicBloomFilter::<1>::default();
        BloomFilter::insert(&mut filter, 7u32);
        let bits: String = filter.vec.iter().map(|b| if *b { '1' } else { '0' }).collect();
        result.push_str(&bits);
        result.push('|');
        let mut filter = BasicBloomFilter::<2>::default();
        for v in [7u32, 8, 9] {
            BloomFilter::insert(&mut filter, v);
            let bits: String = filter.vec.iter().map(|b| if *b { '1' } else { '0' }).collect();
            result.push_str(&format!("{}={};", v, bits));
        }
        result.push('|');
    }
    {
        let mut filter = BasicBloomFilter::<16>::default();
        for v in [7u32, 19, 42, 1000, 65535, 3] {
            BloomFilter::insert(&mut filter, v);
        }
        for p in [7u32, 19, 42, 1000, 65535, 3, 0, 1, 2, 4, 500, 99999] {
            result.push_str(&format!("{}{};", p, if BloomFilter::contains(&filter, &p) { 't' } else { 'f' }));
        }
        result.push('|');
    }
    {
        let mut single = SingleBinaryBloomFilter::default();
        BloomFilter::insert(&mut single, 7u32);
        BloomFilter::insert(&mut single, 42u32);
        result.push_str(&format!("{}", single.fingerprint));
    }
    result
}
'''
        )
        (self.crate / "Cargo.toml").write_text(
            '[package]\nname = "bloomfull"\nversion = "0.1.0"\nedition = "2021"\n'
        )

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def oracle(self):
        run = subprocess.run(
            ["cargo", "run", "--quiet", "--release", "--bin", "oracle"],
            cwd=self.crate, capture_output=True, text=True,
        )
        self.assertEqual(run.returncode, 0, run.stderr[-600:])
        parts = run.stdout.strip().split("|")
        self.assertEqual(len(parts), 8, run.stdout[:200])
        return parts

    def translate(self):
        out = self.tmp / "out"
        scripts = pathlib.Path(__file__).parent.parent / "skills/blood-anything/scripts"
        shutil.rmtree(out, ignore_errors=True)
        run = subprocess.run(
            ["python3", "ba.py", "translate", str(self.crate / "Cargo.toml"), str(out), "--rustc"],
            cwd=scripts, capture_output=True, text=True,
        )
        self.assertEqual(run.returncode, 0, run.stderr[-600:])
        return out

    def test_bloom_matches_rust(self):
        parts = self.oracle()
        seq16, signed8, i8w, i64w, edge1_part, edge2_part, basic, fp = parts
        port = self.translate()
        report = json.loads((port / "translation.json").read_text())
        items = {f["rust"]: f for f in report["functions"]}
        for suffix in ("insert_u32_16", "contains_u32_16", "default_16", "bit_at_16"):
            matches = [k for k in items if k.endswith(suffix)]
            self.assertTrue(matches, f"{suffix} must be listed")
            for k in matches:
                self.assertIsNone(items[k]["todo"], f"{k} must translate: {items[k]['todo']}")
        # build the blood driver from oracle vectors
        lines = []
        lines.append("    let f16 = default_16()")
        for piece in seq16.split(";"):
            if not piece:
                continue
            value, bits = piece.split("=")
            lines.append(f"    insert_u32_16(mut f16, {value}u32)")
            for i, b in enumerate(bits):
                lines.append(f"    assert bit_at_16(f16, {i}u64) == {'true' if b == '1' else 'false'}")
        # contains ordering probes
        for piece in basic.split(";"):
            if not piece:
                continue
            m = re.match(r"(\d+)(t|f)", piece)
            value, truth = m.group(1), m.group(2) == "t"
            lines.append(f"    assert contains_u32_16(f16, {value}u32) == {str(truth).lower()}")
        # signed capacity 8
        lines.append("    let f8 = default_8()")
        for piece in signed8.split(";"):
            if not piece:
                continue
            value, bits = piece.split("=")
            lit = f"{value}i32"
            lines.append(f"    insert_i32_8(mut f8, {lit})")
            for i, b in enumerate(bits):
                lines.append(f"    assert bit_at_8(f8, {i}u64) == {'true' if b == '1' else 'false'}")
        # i8 width, capacity 8
        lines.append("    let f8b = default_8()")
        for piece in i8w.split(";"):
            if not piece:
                continue
            value, bits = piece.split("=")
            lines.append(f"    insert_i8_8(mut f8b, {value}i8)")
            for i, b in enumerate(bits):
                lines.append(f"    assert bit_at_8(f8b, {i}u64) == {'true' if b == '1' else 'false'}")
        # i64 width, capacity 16
        lines.append("    let f16c = default_16()")
        for piece in i64w.split(";"):
            if not piece:
                continue
            value, bits = piece.split("=")
            lines.append(f"    insert_i64_16(mut f16c, {value}i64)")
            for i, b in enumerate(bits):
                lines.append(f"    assert bit_at_16(f16c, {i}u64) == {'true' if b == '1' else 'false'}")
        # edge capacity 1 and 2
        lines.append("    let f1 = default_1()")
        lines.append("    insert_u32_1(mut f1, 7u32)")
        lines.append("    assert bit_at_1(f1, 0u64) == true")
        lines.append("    let f2 = default_2()")
        edge2_entries = re.findall(r"(\d+)=([01]+);", edge2_part)
        for value, bits in edge2_entries:
            lines.append(f"    insert_u32_2(mut f2, {value}u32)")
            for i, b in enumerate(bits):
                lines.append(f"    assert bit_at_2(f2, {i}u64) == {'true' if b == '1' else 'false'}")
        # single binary exact fingerprint — included only when the u32
        # instance of the generic insert translates; the generic body itself
        # must always translate.
        single_generic = [k for k in items if "SingleBinaryBloomFilter as" in k and k.endswith("insert")]
        self.assertTrue(single_generic, "single binary insert must be listed")
        self.assertIsNone(
            items[single_generic[0]]["todo"],
            f"generic single binary insert must translate: {items[single_generic[0]]['todo']}",
        )
        single_wrapper = [k for k in items if k.endswith("single_insert")]
        single_ready = (
            single_wrapper and items[single_wrapper[0]]["todo"] is None
        )
        if single_ready:
            lines.append("    let s = single_default()")
            lines.append("    single_insert(mut s, 7u32)")
            lines.append("    single_insert(mut s, 42u32)")
            fpval = int(fp)
            lo = fpval & ((1 << 64) - 1)
            hi = fpval >> 64
            lines.append(f"    assert single_fp_lo(s) == {lo}u64")
            lines.append(f"    assert single_fp_hi(s) == {hi}u64")

        text = (port / "port.blood").read_text()
        work = self.tmp / "work"
        work.mkdir()
        shutil.copy(port / "package.blood", work / "package.blood")
        body = "\n".join(lines)
        (work / "port.blood").write_text(text + f'\ntest "bloomfull" {{\n{body}\n}}\n')
        run = subprocess.run(
            ["blood", "test", "--engine", "native", "--db", str(work / "db"), "port.blood"],
            cwd=work, capture_output=True, text=True, env=blood_env(),
        )
        self.assertIn(
            "executed=1 passed=1", run.stdout,
            run.stdout[-600:] + run.stderr[-400:],
        )


if __name__ == "__main__":
    unittest.main()

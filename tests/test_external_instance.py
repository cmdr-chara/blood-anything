import json
import subprocess
import tempfile
import unittest
from pathlib import Path

CLI = [
    "python3",
    "/tmp/ba-extwit/skills/blood-anything/scripts/ba.py",
    "translate",
    "--rustc",
]

DEP = '''
pub fn generic_count<T: Copy>(n: u32, tag: T) -> u32 {
    if n == 0 {
        0
    } else {
        1 + generic_count(n - 1, tag)
    }
}

pub fn even<T: Copy>(n: u32, tag: T) -> bool {
    if n == 0 {
        true
    } else {
        odd(n - 1, tag)
    }
}

pub fn odd<T: Copy>(n: u32, tag: T) -> bool {
    if n == 0 {
        false
    } else {
        even(n - 1, tag)
    }
}
'''

DEP_MUT = '''
pub fn fill_first<T: Copy>(v: u8, tag: T) -> u8 {
    let mut arr = [0u8; 58];
    let buf: &mut [u8] = &mut arr;
    buf[0] = v;
    arr[0]
}

pub fn fill_len1<T: Copy>(v: u8, tag: T) -> u8 {
    let mut arr = [0u8; 1];
    let buf: &mut [u8] = &mut arr;
    buf[0] = v;
    arr[0]
}

pub fn fill_early<T: Copy>(v: u8, tag: T) -> u8 {
    let mut arr = [0u8; 58];
    if v == 0 {
        return 255;
    }
    let buf: &mut [u8] = &mut arr;
    buf[0] = v;
    if v > 50 {
        return arr[0];
    }
    arr[0]
}

fn write_head(buf: &mut [u8], v: u8) {
    buf[0] = v;
}

pub fn fill_call<T: Copy>(v: u8, tag: T) -> u8 {
    let mut arr = [0u8; 58];
    write_head(&mut arr, v);
    arr[0]
}

pub fn fill_call_indirect<T: Copy>(v: u8, tag: T) -> u8 {
    let mut arr = [0u8; 58];
    let buf: &mut [u8] = &mut arr;
    write_head(buf, v);
    arr[0]
}

fn take_view(buf: &mut [u8]) -> &mut [u8] {
    buf
}

pub fn fill_view_return<T: Copy>(v: u8, tag: T) -> u8 {
    let mut arr = [0u8; 58];
    {
        let buf = take_view(&mut arr);
        buf[0] = v;
    }
    arr[0]
}

pub fn fill_two_disjoint<T: Copy>(v: u8, tag: T) -> u8 {
    let mut arr = [0u8; 58];
    write_head(&mut arr, v);
    write_head(&mut arr, v + 1);
    arr[0]
}

pub fn fill_nested_caller<T: Copy>(v: u8, tag: T) -> u8 {
    fill_call(v, tag) + 1
}
'''

APP_MUT = '''
pub fn probe(x: u32) -> u32 {
    gxdep::fill_first((x % 100) as u8, 0u8) as u32
}

pub fn probe_len1(x: u32) -> u32 {
    gxdep::fill_len1((x % 100) as u8, 0u8) as u32
}

pub fn probe_early(x: u32) -> u32 {
    gxdep::fill_early((x % 100) as u8, 0u8) as u32
}

pub fn probe_call(x: u32) -> u32 {
    gxdep::fill_call((x % 100) as u8, 0u8) as u32
}

pub fn probe_indirect(x: u32) -> u32 {
    gxdep::fill_call_indirect((x % 100) as u8, 0u8) as u32
}

pub fn probe_view_return(x: u32) -> u32 {
    gxdep::fill_view_return((x % 100) as u8, 0u8) as u32
}

pub fn probe_disjoint(x: u32) -> u32 {
    gxdep::fill_two_disjoint((x % 100) as u8, 0u8) as u32
}

pub fn probe_two_levels(x: u32) -> u32 {
    gxdep::fill_nested_caller((x % 100) as u8, 0u8) as u32
}
'''

APP_TWO_CALLERS = '''
pub fn probe(x: u32) -> u32 {
    gxdep::generic_count(x % 8, 0u8)
}

pub fn probe_indirect(x: u32) -> u32 {
    probe(x) + gxdep::generic_count(x % 4, 0u8)
}
'''

APP_MUTUAL = '''
pub fn probe_parity(x: u32) -> u32 {
    if gxdep::even(x % 6, 0u8) {
        1
    } else {
        0
    }
}
'''

APP = '''
pub fn probe(x: u32) -> u32 {
    gxdep::generic_count(x % 8, 0u8)
}
'''

# A parametric caller keeps the substitution non-concrete: the original
# key cannot instance and the body must stay a hard TODO.
APP_PARAMETRIC = '''
pub fn probe<T: Copy>(x: u32, tag: T) -> u32 {
    gxdep::generic_count(x % 8, tag)
}
'''


def build_crates(root: Path, app_source: str, dep_source: str = DEP) -> Path:
    dep = root / "dep"
    app = root / "app"
    (dep / "src").mkdir(parents=True)
    (app / "src").mkdir(parents=True)
    (dep / "Cargo.toml").write_text(
        '[package]\nname = "gxdep"\nversion = "0.1.0"\nedition = "2021"\n'
    )
    (dep / "src/lib.rs").write_text(dep_source)
    (app / "Cargo.toml").write_text(
        '[package]\nname = "gxapp"\nversion = "0.1.0"\nedition = "2021"\n'
        "\n[dependencies]\ngxdep = { path = \"../dep\" }\n"
    )
    (app / "src/lib.rs").write_text(app_source)
    return app / "Cargo.toml"


class ExternalInstance(unittest.TestCase):
    def translate(self, root: Path, app_source: str, dep_source: str = DEP):
        manifest = build_crates(root, app_source, dep_source)
        out = root / "out"
        subprocess.run(CLI + [str(manifest), str(out)], capture_output=True, timeout=280)
        data = json.loads((out / "translation.json").read_text())
        return data, out

    def test_recursive_external_generic_instances_and_matches_rust(self):
        with tempfile.TemporaryDirectory() as tmp:
            data, out = self.translate(Path(tmp), APP)
            probe = next(f for f in data["functions"] if f["name"] == "probe")
            self.assertIsNone(probe.get("todo"), probe.get("todo"))
            inst = next(
                (i for i in data.get("instances", []) if "generic_count" in i["name"]), None
            )
            self.assertIsNotNone(inst, "concrete instance missing")
            self.assertIsNone(inst.get("todo"), inst.get("todo"))
            port = (out / "port.blood").read_text()
            # The instance is monomorphic: no leftover type parameters.
            self.assertIn("pub fn Ext_gxdep__generic_count__u8(arg0: u32, arg1: u8)", port)
            # The recursion is a positional self-call, not an expansion.
            self.assertIn("Ext_gxdep__generic_count__u8(baMa0x5, baMa0x2)", port)
            test = out / "direct_test.blood"
            test.write_text(
                "namespace baport\n\n"
                'test "probe_diff" {\n'
                "    assert probe(0u32) == 0u32\n"
                "    assert probe(7u32) == 7u32\n"
                "    assert probe(8u32) == 0u32\n"
                "    assert probe(23u32) == 7u32\n"
                "    assert probe(100u32) == 4u32\n"
                "}\n"
            )
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db", str(out / "dbt"), str(test)],
                capture_output=True,
                timeout=240,
                cwd=out,
                env={"PATH": "/home/ubuntu/.local/ba-tools:/usr/bin:/bin", "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            report = json.loads(run.stdout)
            self.assertEqual(report.get("passed"), 1, run.stdout[:400])
            self.assertEqual(report.get("failed"), 0)

    def test_two_callers_share_one_instance(self):
        with tempfile.TemporaryDirectory() as tmp:
            data, _ = self.translate(Path(tmp), APP_TWO_CALLERS)
            names = [i["name"] for i in data.get("instances", []) if "generic_count" in i["name"]]
            self.assertEqual(len(names), 1, f"deduplication broken: {names}")
            for f in data["functions"]:
                self.assertIsNone(f.get("todo"), f.get("todo"))

    def test_mutual_recursion_differential(self):
        with tempfile.TemporaryDirectory() as tmp:
            data, out = self.translate(Path(tmp), APP_MUTUAL)
            inst = next(
                (i for i in data.get("instances", []) if "even" in i["name"]), None
            )
            self.assertIsNotNone(inst, "mutual recursion instance missing")
            self.assertIsNone(inst.get("todo"), inst.get("todo"))
            test = out / "direct_test.blood"
            test.write_text(
                "namespace baport\n\n"
                'test "parity_diff" {\n'
                "    assert probe_parity(0u32) == 1u32\n"
                "    assert probe_parity(1u32) == 0u32\n"
                "    assert probe_parity(2u32) == 1u32\n"
                "    assert probe_parity(7u32) == 0u32\n"
                "    assert probe_parity(8u32) == 1u32\n"
                "}\n"
            )
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db", str(out / "dbt"), str(test)],
                capture_output=True,
                timeout=240,
                cwd=out,
                env={"PATH": "/home/ubuntu/.local/ba-tools:/usr/bin:/bin", "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            report = json.loads(run.stdout)
            self.assertEqual(report.get("passed"), 1, run.stdout[:400])
            self.assertEqual(report.get("failed"), 0)

    def test_mutable_unsize_write_through_differential(self):
        with tempfile.TemporaryDirectory() as tmp:
            data, out = self.translate(Path(tmp), APP_MUT, DEP_MUT)
            for f in data["functions"]:
                self.assertIsNone(f.get("todo"), f.get("todo"))
            port = (out / "port.blood").read_text()
            # The write through the view decomposes to an indexed write on
            # the owner array place.
            self.assertIn("baMa0x3[baMa0x6] = baMa0x1", port)
            test = out / "direct_test.blood"
            test.write_text(
                "namespace baport\n\n"
                'test "mut_diff" {\n'
                "    assert probe(42u32) == 42u32\n"
                "    assert probe(123u32) == 23u32\n"
                "    assert probe_len1(7u32) == 7u32\n"
                "    assert probe_early(0u32) == 255u32\n"
                "    assert probe_early(30u32) == 30u32\n"
                "    assert probe_early(60u32) == 60u32\n"
                "    assert probe_early(100u32) == 255u32\n"
                "    assert probe_call(42u32) == 42u32\n"
                "    assert probe_call(123u32) == 23u32\n"
                "    assert probe_indirect(7u32) == 7u32\n"
                "    assert probe_indirect(250u32) == 50u32\n"
                "    assert probe_view_return(99u32) == 99u32\n"
                "    assert probe_disjoint(10u32) == 11u32\n"
                "    assert probe_disjoint(0u32) == 1u32\n"
                "    assert probe_two_levels(42u32) == 43u32\n"
                "}\n"
            )
            run = subprocess.run(
                ["blood", "test", "--engine", "native", "--json", "--db", str(out / "dbt"), str(test)],
                capture_output=True,
                timeout=240,
                cwd=out,
                env={"PATH": "/home/ubuntu/.local/ba-tools:/usr/bin:/bin", "BLOOD_NO_VERDICT_CACHE": "1"},
            )
            report = json.loads(run.stdout)
            self.assertEqual(report.get("passed"), 1, run.stdout[:400])
            self.assertEqual(report.get("failed"), 0)

    def test_parametric_substitution_stays_todo(self):
        with tempfile.TemporaryDirectory() as tmp:
            data, _ = self.translate(Path(tmp), APP_PARAMETRIC)
            probe = next(f for f in data["functions"] if f["name"] == "probe")
            self.assertIsNotNone(probe.get("todo"), "parametric external call must not instance")
            self.assertFalse(
                any("generic_count" in i["name"] for i in data.get("instances", [])),
                "no instance may be seeded for a non-concrete substitution",
            )


if __name__ == "__main__":
    unittest.main()

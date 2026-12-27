import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

SOURCE = r'''
pub struct V(pub u8);
pub fn reverse_all<T>(xs: &mut [T]) { xs.reverse() }
pub fn reverse_part<T>(xs: &mut [T], end: usize) { xs[1..end].reverse() }
pub fn reverse_array<T>(xs: &mut [T; 4]) { xs.reverse() }
pub fn reverse_vec<T>(xs: &mut Vec<T>) { xs.reverse() }
pub fn reverse_temp<T: Clone>(x: T) { vec![x.clone(), x].reverse(); }
pub fn reverse_full_range<T: Clone>(x: T) -> Vec<T> { let mut v = vec![x.clone(), x]; v[..].reverse(); v }
'''

ORACLE_MAIN = r'''
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let mut a = [1u8, 2, 3, 4, 5];
    reverse_all(&mut a);
    println!("all {} {} {} {} {}", a[0], a[1], a[2], a[3], a[4]);
    let mut av = [V(1), V(2), V(3)];
    reverse_all(&mut av);
    println!("affine {} {} {}", av[0].0, av[1].0, av[2].0);
    for end in [1usize, 2, 5] {
        let mut p = [1u8, 2, 3, 4, 5, 6];
        reverse_part(&mut p, end);
        print!("part{end}");
        for x in p { print!(" {x}"); }
        println!();
    }
    let mut q = [1u8, 2, 3, 4];
    reverse_array(&mut q);
    println!("array {} {} {} {}", q[0], q[1], q[2], q[3]);
    let mut r = vec![1u8, 2, 3];
    reverse_vec(&mut r);
    println!("vec {} {} {}", r[0], r[1], r[2]);
    let panic = std::panic::catch_unwind(|| {
        let mut p = [1u8, 2, 3];
        reverse_part(&mut p, 4);
    });
    println!("outofrange {}", if panic.is_err() { "panic" } else { "returned" });
}
'''


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class InplaceReverse(unittest.TestCase):
    def translate(self, source, target):
        result = subprocess.run([*CLI, source, target], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_slice_reverse_swaps_affine_elements_in_place(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "reverse.rs"
            source.write_text(SOURCE)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(SOURCE + ORACLE_MAIN)
            binary = root / "oracle"
            built = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition", "2024", oracle_source, "-O", "-o", binary],
                capture_output=True,
                text=True,
            )
            self.assertEqual(built.returncode, 0, built.stdout + built.stderr)
            rows = {}
            for row in subprocess.check_output([binary], text=True).splitlines():
                parts = row.split()
                rows[parts[0]] = parts[1:]

            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["reverse_all", "reverse_part", "reverse_array", "reverse_vec", "reverse_temp"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["reverse_full_range"]["todo"], "reverse of a non-place")

            assertions = []
            all_row = rows["all"]
            assertions.extend([
                "let a = [1u8, 2u8, 3u8, 4u8, 5u8]",
                "reverse_all<u8>(mut a)",
                f"assert a == [{', '.join(x + 'u8' for x in all_row)}]",
            ])
            affine = rows["affine"]
            assertions.extend([
                "let av = [V { field0: 1u8 }, V { field0: 2u8 }, V { field0: 3u8 }]",
                "reverse_all<V>(mut av)",
                f"assert av[0].field0 == {affine[0]}u8",
                f"assert av[1].field0 == {affine[1]}u8",
                f"assert av[2].field0 == {affine[2]}u8",
            ])
            for end in [1, 2, 5]:
                row = rows[f"part{end}"]
                assertions.extend([
                    f"let p{end} = [1u8, 2u8, 3u8, 4u8, 5u8, 6u8]",
                    f"reverse_part<u8>(mut p{end}, {end}u64)",
                    f"assert p{end} == [{', '.join(x + 'u8' for x in row)}]",
                ])
            assertions.extend([
                "let pv = [V { field0: 1u8 }, V { field0: 2u8 }, V { field0: 3u8 }, V { field0: 4u8 }]",
                "reverse_part<V>(mut pv, 4u64)",
                "assert pv[0].field0 == 1u8",
                "assert pv[1].field0 == 4u8",
                "assert pv[2].field0 == 3u8",
                "assert pv[3].field0 == 2u8",
            ])
            array = rows["array"]
            assertions.extend([
                "let q: [u8; 4] = [1u8, 2u8, 3u8, 4u8]",
                "reverse_array<u8>(mut q)",
                f"assert q == [{', '.join(x + 'u8' for x in array)}]",
            ])
            vec = rows["vec"]
            assertions.extend([
                "let r: Vec<u8> = [1u8, 2u8, 3u8]",
                "reverse_vec<u8>(mut r)",
                f"assert r == [{', '.join(x + 'u8' for x in vec)}]",
            ])
            self.assertEqual(rows["outofrange"], ["panic"])

            test = port / "reverse_test.blood"
            test.write_text("namespace baport\n\ntest \"in-place reverse\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
            check = subprocess.run(
                ["blood", "--db", str(root / "check-db"), "check", "--json", "--all-errors"],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
            native = subprocess.run(
                ["blood", "--db", str(root / "test-db"), "test", "--engine", "native", test.name],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            output = native.stdout + native.stderr
            self.assertIn("executed=1 passed=1 failed=0", output)
            self.assertIn("refused=0", output)

            failing = port / "reverse_failure_test.blood"
            failing.write_text(
                "namespace baport\n\ntest \"reverse range failure\" {\n"
                "    let p = [1u8, 2u8, 3u8]\n"
                "    reverse_part<u8>(mut p, 4u64)\n"
                "}\n"
            )
            native = subprocess.run(
                ["blood", "--db", str(root / "failure-db"), "test", "--engine", "native", failing.name],
                cwd=port,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("failed=1", native.stdout + native.stderr)


if __name__ == "__main__":
    unittest.main()

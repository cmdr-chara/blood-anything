import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_typed import CLI, TOOLCHAIN, installed

CHECKOUT = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", "/tmp/ba-clones/Rust"))

SOURCE = r'''
pub fn repeated(xs: Vec<u8>) -> u64 {
    let mut it = xs.into_iter().peekable();
    let a = match it.peek() { Some(&x) => x as u64, None => 0 };
    let b = match it.peek() { Some(&x) => x as u64, None => 0 };
    let c = match it.next() { Some(x) => x as u64, None => 0 };
    let d = match it.peek() { Some(&x) => x as u64, None => 0 };
    let e = match it.next() { Some(x) => x as u64, None => 0 };
    let f = match it.peek() { Some(&x) => x as u64, None => 0 };
    let g = match it.next() { Some(x) => x as u64, None => 0 };
    let h = match it.peek() { Some(&x) => x as u64, None => 0 };
    (a << 56) | (b << 48) | (c << 40) | (d << 32) | (e << 24) | (f << 16) | (g << 8) | h
}

pub fn tail(xs: Vec<u8>) -> Vec<u8> {
    let mut it = xs.into_iter().peekable();
    let _ = it.next();
    let _ = it.peek();
    let mut rest = vec![99];
    rest.extend(it);
    rest
}

pub fn front_le<T: Ord>(left: Vec<T>, right: Vec<T>) -> bool {
    let mut left = left.into_iter().peekable();
    let mut right = right.into_iter().peekable();
    match (left.peek(), right.peek()) {
        (Some(l), Some(r)) => l <= r,
        (Some(_), None) => false,
        (None, Some(_)) => true,
        (None, None) => true,
    }
}

pub fn front_u8(left: Vec<u8>, right: Vec<u8>) -> bool { front_le(left, right) }

fn effect(order: &mut u64) -> Vec<u8> {
    *order += 1;
    vec![7, 8]
}

pub fn construct_once() -> u64 {
    let mut order = 0u64;
    let mut it = effect(&mut order).into_iter().peekable();
    let p = match it.peek() { Some(&x) => x as u64, None => 0 };
    let n = match it.next() { Some(x) => x as u64, None => 0 };
    order * 10000 + p * 100 + n
}

pub fn slice_peek(xs: &[u8]) -> u64 {
    let mut it = xs.iter().copied().peekable();
    match it.peek() { Some(x) => *x as u64, None => 0 }
}
'''

ORACLE_MAIN = r'''
fn print_vec(name: &str, values: Vec<u8>) {
    print!("{name}");
    for value in values { print!(" {value}"); }
    println!();
}
fn main() {
    for (index, xs) in [vec![], vec![7u8], vec![7, 9, 11]].into_iter().enumerate() {
        println!("repeated{index} {}", repeated(xs));
    }
    print_vec("tail0", tail(vec![]));
    print_vec("tail1", tail(vec![3]));
    print_vec("tail2", tail(vec![3, 4, 5]));
    println!("fronta {}", front_le(vec![1u8, 2], vec![1u8, 3]));
    println!("frontb {}", front_le(vec![2u8], vec![1u8, 3]));
    println!("frontc {}", front_le::<u8>(vec![], vec![1]));
    println!("frontd {}", front_le::<u8>(vec![1], vec![]));
    println!("fronte {}", front_u8(vec![1, 2], vec![1, 3]));
    println!("once {}", construct_once());
}
'''

STRAND_CASES = [
    [],
    [1],
    [5, 4, 3, 2, 1],
    [1, 2, 3, 4],
    [3, 1, 4, 1, 5, 9, 2, 6],
    [2, 2, 1, 1, 3, 3],
    [255, 0, 128, 127, 128],
]


def u8_list(values):
    return "[" + ", ".join(f"{value}u8" for value in values) + "]"


@unittest.skipUnless(installed(), "requires Blood, cargo and the pinned rustc-dev nightly")
class VecPeekable(unittest.TestCase):
    def translate(self, source, port):
        result = subprocess.run([*CLI, source, port], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def check_and_native(self, root, port, test):
        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            ["blood", "--db", str(root / (test.stem + "-check-db")), "check", "--json", "--all-errors"],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertEqual(json.loads(check.stdout).get("diagnostics"), [])
        native = subprocess.run(
            ["blood", "--db", str(root / (test.stem + "-test-db")), "test", "--engine", "native", test.name],
            cwd=port,
            env=env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
        output = native.stdout + native.stderr
        self.assertIn("executed=1 passed=1 failed=0", output)
        self.assertIn("refused=0", output)

    def test_vec_peekable_matches_rust(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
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

            source = root / "input.rs"
            source.write_text(SOURCE)
            port = root / "port"
            self.translate(source, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            for name in ["repeated", "tail", "front_le", "front_u8", "construct_once"]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["slice_peek"]["todo"], "method std::iter::Peekable::<I>::peek")
            instances = {item["name"]: item for item in report.get("instances", [])}
            self.assertIsNone(instances["front_le__u8"]["todo"])

            expected_tails = {
                name: "[" + ", ".join(f"{value}u8" for value in values) + "]"
                for name, values in rows.items()
                if name.startswith("tail")
            }
            assertions = [
                f"assert repeated([]) == {rows['repeated0'][0]}u64",
                f"assert repeated([7u8]) == {rows['repeated1'][0]}u64",
                f"assert repeated([7u8, 9u8, 11u8]) == {rows['repeated2'][0]}u64",
                f"assert tail([]) == {expected_tails['tail0']}",
                f"assert tail([3u8]) == {expected_tails['tail1']}",
                f"assert tail([3u8, 4u8, 5u8]) == {expected_tails['tail2']}",
                f"assert front_le<u8>([1u8, 2u8], [1u8, 3u8]) == {rows['fronta'][0]}",
                f"assert front_le<u8>([2u8], [1u8, 3u8]) == {rows['frontb'][0]}",
                f"assert front_le<u8>([], [1u8]) == {rows['frontc'][0]}",
                f"assert front_le<u8>([1u8], []) == {rows['frontd'][0]}",
                "assert front_le__u8([1u8, 2u8], [1u8, 3u8])",
                f"assert front_u8([1u8, 2u8], [1u8, 3u8]) == {rows['fronte'][0]}",
                f"assert construct_once() == {rows['once'][0]}u64",
            ]
            test = port / "vec_peekable_test.blood"
            test.write_text("namespace baport\n\ntest \"vec peekable cursor\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)

    def test_real_strand_sort_matches_rust(self):
        real = CHECKOUT / "src/sorting/strand_sort.rs"
        if not real.exists():
            self.skipTest("TheAlgorithms checkout unavailable")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rust_source = real.read_text()
            emitter = '''
fn emit(name: &str, input: Vec<u8>) {
    let mut values = input;
    strand_sort(&mut values);
    print!("{name}");
    for value in values { print!(" {value}"); }
    println!();
}
fn main() {
'''
            for index, case in enumerate(STRAND_CASES):
                emitter += f"    emit(\"case{index}\", vec!{case!r});\n".replace("'", "")
            emitter += '''    print!("merge");
    for value in merge_sorted(vec![1, 3, 5], vec![1, 2, 6]) { print!(" {value}"); }
    println!();
}
'''
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(rust_source + emitter)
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
                if parts:
                    rows[parts[0]] = [int(value) for value in parts[1:]]

            wrapper = root / "wrapper.rs"
            wrapper.write_text(
                f"#[path = {json.dumps(str(real.resolve()))}]\nmod strand_impl;\n"
                "pub use strand_impl::strand_sort;\n"
                "pub fn strand_u8(xs: &mut Vec<u8>) { strand_sort(xs) }\n"
            )
            port = root / "port"
            self.translate(wrapper, port)
            report = json.loads((port / "translation.json").read_text())
            items = {item["name"]: item for item in report["functions"]}
            self.assertIsNone(items["strand_sort"]["todo"])
            self.assertIsNone(items["merge_sorted"]["todo"])
            self.assertIsNone(items["strand_u8"]["todo"])
            instances = {item["name"]: item for item in report.get("instances", [])}
            self.assertIsNone(instances["strand_sort__u8"]["todo"])
            self.assertIsNone(instances["merge_sorted__u8"]["todo"])

            assertions = []
            for index, case in enumerate(STRAND_CASES):
                assertions.extend([
                    f"let case{index}: Vec<u8> = {u8_list(case)}",
                    f"strand_sort<u8>(mut case{index})",
                    f"assert case{index} == {u8_list(rows[f'case{index}'])}",
                ])
            assertions.extend([
                "let instance: Vec<u8> = [5u8, 4u8, 3u8, 2u8, 1u8]",
                "strand_sort__u8(mut instance)",
                "assert instance == [1u8, 2u8, 3u8, 4u8, 5u8]",
                "let caller: Vec<u8> = [255u8, 0u8, 128u8, 127u8, 128u8]",
                "strand_u8(mut caller)",
                "assert caller == [0u8, 127u8, 128u8, 128u8, 255u8]",
                f"assert merge_sorted<u8>([1u8, 3u8, 5u8], [1u8, 2u8, 6u8]) == {u8_list(rows['merge'])}",
                f"assert merge_sorted__u8([1u8, 3u8, 5u8], [1u8, 2u8, 6u8]) == {u8_list(rows['merge'])}",
            ])
            test = port / "strand_test.blood"
            test.write_text("namespace baport\n\ntest \"real strand sort\" {\n    " + "\n    ".join(assertions) + "\n}\n")
            self.check_and_native(root, port, test)


if __name__ == "__main__":
    unittest.main()

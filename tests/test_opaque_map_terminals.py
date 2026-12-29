"""Map adapters on opaque IntoIterator inputs across terminals.

A map adapter directly on an opaque input threads the projection cursor
through the same loop the collect path already used. The transformation
is operation-for-operation the Rust map forwarding: each polled item is
mapped exactly once, in order, before the terminal consumes it.

Pins:
- sum, fold, any, count and collect of a mapped opaque input are bitwise
  with the cargo oracle, including the empty input and a two-level
  instantiation chain.
- filter on an opaque input discards elements through a continue in the
  loop body: poll order and per-item predicate evaluation match the Rust
  forwarding exactly, verified bitwise including the all-filtered case.
- map/filter chains of any length meet every item in the Rust chaining
  order, verified bitwise in both composition orders.
- skip discards the first n items through a post-poll counter: poll order
  is unchanged, so the discard is exact including the skip-everything
  case. take needs pre-poll control and stays an honest refusal.
- enumerate pairs items with their running index through a counter
  incrementing exactly once per item at its chain position — exact in
  either composition order.
"""

import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent

LIB = r"""
pub struct CountIt {
    data: Vec<u64>,
    pos: usize,
}
impl CountIt {
    pub fn new(data: Vec<u64>) -> Self { CountIt { data, pos: 0 } }
}
impl Iterator for CountIt {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        if self.pos < self.data.len() {
            let v = self.data[self.pos];
            self.pos += 1;
            Some(v)
        } else {
            None
        }
    }
}

pub fn map_sum<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().map(|x| x + 10).sum::<u64>()
}

pub fn map_fold<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().map(|x| x * 2).fold(100u64, |acc, x| acc + x)
}

pub fn map_any<I>(a: I) -> bool where I: IntoIterator<Item = u64> {
    a.into_iter().map(|x| x + 1).any(|x| x > 5)
}

pub fn map_count<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().map(|x| x % 3).count() as u64
}

pub fn map_collect_len<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().map(|x| x + 100).collect::<Vec<u64>>().len() as u64
}

pub fn drive_sum() -> u64 {
    map_sum(CountIt::new(vec![1, 2, 3]))
}

pub fn drive_sum_empty() -> u64 {
    map_sum(CountIt::new(vec![]))
}

pub fn drive_fold() -> u64 {
    map_fold(CountIt::new(vec![1, 2]))
}

pub fn drive_any_true() -> u64 {
    if map_any(CountIt::new(vec![5, 1])) { 100 } else { 7 }
}

pub fn drive_any_false() -> u64 {
    if map_any(CountIt::new(vec![1, 2])) { 100 } else { 9 }
}

pub fn drive_count() -> u64 {
    map_count(CountIt::new(vec![1, 2, 3, 4]))
}

pub fn drive_collect_len() -> u64 {
    map_collect_len(CountIt::new(vec![7, 8]))
}

fn middle_layer(a: Vec<u64>) -> u64 {
    map_sum(CountIt::new(a))
}
pub fn drive_two_level() -> u64 {
    middle_layer(vec![5, 5])
}

pub fn map_all<I>(a: I) -> bool where I: IntoIterator<Item = u64> {
    a.into_iter().map(|x| x + 1).all(|x| x > 1)
}

pub fn map_find<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().map(|x| x * 3).find(|x| x > &4).unwrap_or(99)
}

pub fn map_min<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().map(|x| x + 7).min().unwrap_or(99)
}

pub fn map_max<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().map(|x| x + 7).max().unwrap_or(99)
}

pub fn map_product<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().map(|x| x + 1).product::<u64>()
}

pub fn drive_all_true() -> u64 {
    if map_all(CountIt::new(vec![3, 4])) { 100 } else { 7 }
}

pub fn drive_all_false() -> u64 {
    if map_all(CountIt::new(vec![0, 4])) { 100 } else { 9 }
}

pub fn drive_find_hit() -> u64 {
    map_find(CountIt::new(vec![1, 2, 5]))
}

pub fn drive_find_miss() -> u64 {
    map_find(CountIt::new(vec![1, 1]))
}

pub fn drive_min() -> u64 {
    map_min(CountIt::new(vec![5, 2, 9]))
}

pub fn drive_max() -> u64 {
    map_max(CountIt::new(vec![5, 2, 9]))
}

pub fn drive_min_empty() -> u64 {
    map_min(CountIt::new(vec![]))
}

pub fn drive_product() -> u64 {
    map_product(CountIt::new(vec![1, 2, 3]))
}

// Frontier pins: position and filter on opaque inputs stay refused.
pub fn map_pos<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().map(|x| x + 1).position(|x| x > 3).map(|p| p as u64).unwrap_or(99)
}
pub fn drive_pos() -> u64 {
    map_pos(CountIt::new(vec![1, 9]))
}

pub fn filter_sum<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().filter(|x| x % 2 == 0).sum::<u64>()
}

pub fn filter_count<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().filter(|x| x % 2 == 1).count() as u64
}

pub fn drive_filter_sum() -> u64 {
    filter_sum(CountIt::new(vec![1, 2, 3, 4]))
}

pub fn drive_filter_empty() -> u64 {
    filter_sum(CountIt::new(vec![1, 3]))
}

pub fn drive_filter_count() -> u64 {
    filter_count(CountIt::new(vec![1, 4, 5]))
}

// Two-level chains in both orders: the adapters must meet every item in
// the Rust chaining order.
pub fn mf_sum<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().map(|x| x + 1).filter(|x| x % 2 == 0).sum::<u64>()
}

pub fn fm_sum<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().filter(|x| x % 2 == 0).map(|x| x + 1).sum::<u64>()
}

pub fn mmf_max<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().map(|x| x * 2).map(|x| x + 1).filter(|x| x % 4 == 1).max().unwrap_or(99)
}

pub fn drive_mf() -> u64 {
    mf_sum(CountIt::new(vec![1, 2, 3]))
}

pub fn drive_fm() -> u64 {
    fm_sum(CountIt::new(vec![1, 2, 4]))
}

pub fn drive_mmf() -> u64 {
    mmf_max(CountIt::new(vec![1, 2, 3, 4]))
}

// skip discards the first n polled items; every item is still polled
// exactly once in order, so the post-poll discard counter is exact.
pub fn skip_sum<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().skip(2).sum::<u64>()
}

pub fn skip_map_sum<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().skip(1).map(|x| x * 2).sum::<u64>()
}

pub fn map_skip_sum<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().map(|x| x * 2).skip(1).sum::<u64>()
}

pub fn skip_filter_max<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().skip(2).filter(|x| x % 2 == 0).max().unwrap_or(99)
}

pub fn drive_skip() -> u64 {
    skip_sum(CountIt::new(vec![10, 20, 1, 2]))
}

pub fn drive_skip_all() -> u64 {
    skip_sum(CountIt::new(vec![10]))
}

pub fn drive_skip_map() -> u64 {
    skip_map_sum(CountIt::new(vec![5, 3, 1]))
}

pub fn drive_map_skip() -> u64 {
    map_skip_sum(CountIt::new(vec![5, 3, 1]))
}

pub fn drive_skip_filter() -> u64 {
    skip_filter_max(CountIt::new(vec![9, 9, 4, 3, 8]))
}

// min_by/max_by with a reversed comparator: the user closure decides,
// so min_by must return the largest element here.
pub fn minby_rev<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().map(|x| x + 1).min_by(|x, y| y.cmp(x)).unwrap_or(99)
}

pub fn maxby_rev<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().filter(|x| x % 2 == 1).max_by(|x, y| y.cmp(x)).unwrap_or(99)
}

pub fn drive_minby() -> u64 {
    minby_rev(CountIt::new(vec![3, 1, 4]))
}

pub fn drive_maxby() -> u64 {
    maxby_rev(CountIt::new(vec![3, 1, 4, 5]))
}

// enumerate pairs every forwarded item with its running index; the
// counter increments exactly once per item passing through its chain
// position.
pub fn enum_map_sum<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().enumerate().map(|x| (x.0 as u64) * 10 + x.1).sum::<u64>()
}

pub fn filter_enum_sum<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().filter(|x| x % 2 == 0).enumerate().map(|x| (x.0 as u64) * 100 + x.1).sum::<u64>()
}

pub fn enum_skip_fold<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().enumerate().skip(1).fold(0u64, |acc, x| acc + (x.0 as u64) + x.1)
}

pub fn drive_enum_map() -> u64 {
    enum_map_sum(CountIt::new(vec![3, 4]))
}

pub fn drive_filter_enum() -> u64 {
    filter_enum_sum(CountIt::new(vec![1, 2, 4, 5]))
}

pub fn drive_enum_skip() -> u64 {
    enum_skip_fold(CountIt::new(vec![7, 8, 9]))
}

// Frontier pin: unsupported adapters in the chain stay refused — take
// needs pre-poll control the loop shape has no representation for.
pub fn take_sum<I>(a: I) -> u64 where I: IntoIterator<Item = u64> {
    a.into_iter().map(|x| x + 1).take(2).sum::<u64>()
}
pub fn drive_take() -> u64 {
    take_sum(CountIt::new(vec![1, 2]))
}
"""

ORACLE = LIB + r"""
fn main() {
    println!("drive_sum value {}", drive_sum());
    println!("drive_sum_empty value {}", drive_sum_empty());
    println!("drive_fold value {}", drive_fold());
    println!("drive_any_true value {}", drive_any_true());
    println!("drive_any_false value {}", drive_any_false());
    println!("drive_count value {}", drive_count());
    println!("drive_collect_len value {}", drive_collect_len());
    println!("drive_two_level value {}", drive_two_level());
    println!("drive_all_true value {}", drive_all_true());
    println!("drive_all_false value {}", drive_all_false());
    println!("drive_find_hit value {}", drive_find_hit());
    println!("drive_find_miss value {}", drive_find_miss());
    println!("drive_min value {}", drive_min());
    println!("drive_max value {}", drive_max());
    println!("drive_min_empty value {}", drive_min_empty());
    println!("drive_product value {}", drive_product());
    println!("drive_filter_sum value {}", drive_filter_sum());
    println!("drive_filter_empty value {}", drive_filter_empty());
    println!("drive_filter_count value {}", drive_filter_count());
    println!("drive_mf value {}", drive_mf());
    println!("drive_fm value {}", drive_fm());
    println!("drive_mmf value {}", drive_mmf());
    println!("drive_skip value {}", drive_skip());
    println!("drive_skip_all value {}", drive_skip_all());
    println!("drive_skip_map value {}", drive_skip_map());
    println!("drive_map_skip value {}", drive_map_skip());
    println!("drive_skip_filter value {}", drive_skip_filter());
    println!("drive_minby value {}", drive_minby());
    println!("drive_maxby value {}", drive_maxby());
    println!("drive_enum_map value {}", drive_enum_map());
    println!("drive_filter_enum value {}", drive_filter_enum());
    println!("drive_enum_skip value {}", drive_enum_skip());
}
"""

COUNTERS = ["listed", "picked", "executed", "passed", "failed", "skipped", "refused"]


def parse_counters(output):
    counts = {}
    for token in output.replace("ok ", "").split():
        if "=" in token:
            name, _, value = token.partition("=")
            if name in COUNTERS and value.isdigit():
                counts[name] = int(value)
    return counts


class OpaqueMapTerminalsTest(unittest.TestCase):
    def test_opaque_map_terminals(self):
        blood = shutil.which("blood")
        if not blood:
            raise unittest.SkipTest("requires blood on PATH")
        holder = tempfile.TemporaryDirectory(prefix="ba-opmap-")
        self.addCleanup(holder.cleanup)
        work = pathlib.Path(holder.name)

        lib_src = work / "lib.rs"
        lib_src.write_text(LIB)
        oracle_src = work / "oracle.rs"
        oracle_src.write_text(ORACLE)
        build = subprocess.run(
            ["rustup", "run", "nightly-2026-10-01", "rustc", "-O", str(oracle_src), "-o", str(work / "oracle_bin")],
            capture_output=True, text=True,
        )
        if build.returncode != 0:
            raise AssertionError(f"oracle compile failed: {build.stderr[-400:]}")
        run = subprocess.run([str(work / "oracle_bin")], capture_output=True, text=True)
        oracle = {}
        for line in run.stdout.strip().splitlines():
            parts = line.split()
            if len(parts) == 3 and parts[1] == "value":
                oracle[parts[0]] = int(parts[2])
        # Discrimination: sum is elements plus ten each (36), fold starts
        # at 100 and doubles each (106), empty sum is zero.
        self.assertEqual(oracle.get("drive_sum"), 36, oracle)
        self.assertEqual(oracle.get("drive_sum_empty"), 0, oracle)
        self.assertEqual(oracle.get("drive_fold"), 106, oracle)
        self.assertEqual(oracle.get("drive_any_true"), 100, oracle)
        self.assertEqual(oracle.get("drive_any_false"), 9, oracle)
        self.assertEqual(oracle.get("drive_count"), 4, oracle)
        self.assertEqual(oracle.get("drive_collect_len"), 2, oracle)
        self.assertEqual(oracle.get("drive_two_level"), 30, oracle)
        self.assertEqual(oracle.get("drive_all_true"), 100, oracle)
        self.assertEqual(oracle.get("drive_all_false"), 9, oracle)
        self.assertEqual(oracle.get("drive_find_hit"), 6, oracle)
        self.assertEqual(oracle.get("drive_find_miss"), 99, oracle)
        self.assertEqual(oracle.get("drive_min"), 9, oracle)
        self.assertEqual(oracle.get("drive_max"), 16, oracle)
        self.assertEqual(oracle.get("drive_min_empty"), 99, oracle)
        self.assertEqual(oracle.get("drive_product"), 24, oracle)
        self.assertEqual(oracle.get("drive_filter_sum"), 6, oracle)
        self.assertEqual(oracle.get("drive_filter_empty"), 0, oracle)
        self.assertEqual(oracle.get("drive_filter_count"), 2, oracle)
        self.assertEqual(oracle.get("drive_mf"), 6, oracle)
        self.assertEqual(oracle.get("drive_fm"), 8, oracle)
        self.assertEqual(oracle.get("drive_mmf"), 9, oracle)
        self.assertEqual(oracle.get("drive_skip"), 3, oracle)
        self.assertEqual(oracle.get("drive_skip_all"), 0, oracle)
        self.assertEqual(oracle.get("drive_skip_map"), 8, oracle)
        self.assertEqual(oracle.get("drive_map_skip"), 8, oracle)
        self.assertEqual(oracle.get("drive_skip_filter"), 8, oracle)
        self.assertEqual(oracle.get("drive_minby"), 5, oracle)
        self.assertEqual(oracle.get("drive_maxby"), 1, oracle)
        self.assertEqual(oracle.get("drive_enum_map"), 17, oracle)
        self.assertEqual(oracle.get("drive_filter_enum"), 106, oracle)
        self.assertEqual(oracle.get("drive_enum_skip"), 20, oracle)

        target = work / "out"
        result = subprocess.run(
            ["python3", str(REPO / "skills/blood-anything/scripts/ba.py"),
             "translate", "--rustc", str(lib_src), str(target)],
            cwd=REPO, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        port = (target / "port.blood").read_text()

        # Frontier pins: position indexes into the loop and multi-adapter
        # chains exceed the single-adapter threading — honest refusals.
        self.assertIn("TODO map_pos", port, "position on opaque map chains must stay refused for now")
        self.assertIn("TODO take_sum", port, "unsupported adapters in chains must stay refused")

        env = dict(os.environ, BLOOD_NO_VERDICT_CACHE="1")
        check = subprocess.run(
            [blood, "check", "--json", "--all-errors", "--db", str(work / "checkdb"), "port.blood"],
            capture_output=True, text=True, cwd=target, env=env,
        )
        self.assertEqual(check.returncode, 0, check.stderr[-400:] + check.stdout[-400:])

        for name, expected in sorted(oracle.items()):
            self.assertNotIn(f"TODO {name}", port, f"{name} stayed TODO")
            probe = target / f"probe_{name}.blood"
            probe.write_text(
                f'test "probe {name}" {{\n    assert baport.{name}() == {expected}u64\n}}\n'
            )
            db = work / f"db_{name}"
            db.mkdir()
            outcome = subprocess.run(
                [blood, "--db", str(db), "test", "--engine", "native", probe.name],
                capture_output=True, text=True, cwd=target, env=env,
            )
            counts = parse_counters(outcome.stdout + outcome.stderr)
            self.assertEqual(
                counts,
                {"listed": counts.get("listed", 0), "picked": 1, "executed": 1, "passed": 1,
                 "failed": 0, "skipped": 0, "refused": 0},
                f"{name}: counters {counts} in {outcome.stdout[-200:]}{outcome.stderr[-200:]}",
            )
            self.assertEqual(outcome.returncode, 0, f"{name}: {outcome.stdout[-200:]}{outcome.stderr[-200:]}")


if __name__ == "__main__":
    unittest.main()

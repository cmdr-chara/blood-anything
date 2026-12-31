import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/blood-anything"
CLI = [sys.executable, SKILL / "scripts/ba.py", "translate", "--rustc"]
TOOLCHAIN = re.search(
    r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text()
)[1]
CHECKOUT = Path(os.environ.get("BA_ITERTOOLS_CHECKOUT", ROOT.parent / "clones" / "itertools"))

STANDALONE_SOURCE = r'''
use std::cell::Cell;

pub fn storage<const N: usize>() -> [u8; N] { [1; N] }
pub fn fill_sum<const N: usize>(x: u64) -> u64 {
    let mut a = [0u64; N];
    if N > 0 { a[0] = x; }
    let mut sum = 0u64;
    for v in a { sum += v; }
    sum
}
pub fn counted<const N: usize>(counter: &mut u64) -> u64 {
    let a = [{ *counter += 1; *counter }; N];
    if N == 0 { *counter } else { *counter * 100 + a[0] }
}
pub fn use_zero() -> u64 { let mut c = 0; counted::<0>(&mut c) }
pub fn use_three() -> u64 { let mut c = 0; counted::<3>(&mut c) }
pub fn ident<T, const N: usize>(a: [T; N]) -> [T; N] { a }
pub fn ident_caller() -> u64 { ident::<u64, 2>([4, 5]).iter().sum() }
pub fn twice<T: Copy, const N: usize>(a: [T; N]) -> (T, T) {
    let first = ident(a);
    let second = ident(a);
    (first[0], second[1])
}
pub fn separate<const N: usize>(a: [u64; N]) -> u64 {
    let mut b = a;
    b[0] += 10;
    let c = bump(b);
    let d = bump(b);
    a[0] + 10 * b[0] + 100 * c[0] + 1000 * d[0]
}
pub fn bump<const N: usize>(mut a: [u64; N]) -> [u64; N] {
    if N > 0 { a[0] += 1; }
    a
}
pub fn maparr<const N: usize>(a: [u64; N]) -> [u64; N] { a.map(|x| x + 1) }
pub fn unpack<const N: usize>(a: [Option<u64>; N]) -> [u64; N] { a.map(Option::unwrap) }
pub fn unpack_pair() -> u64 { unpack([Some(5), Some(9)])[1] }
pub fn effectful_unpack<const N: usize>(a: [Option<u64>; N], n: &mut u64) -> [u64; N] {
    a.map({ *n += 1; Option::unwrap })
}
pub struct Slot<T, const N: usize> { values: [T; N], pos: usize }
pub struct Cache<I: Iterator, const N: usize> { state: Option<Slot<I::Item, N>>, iter: I }
pub fn visit<I: Iterator, const N: usize>(cache: &mut Cache<I, N>) -> Option<[I::Item; N]> {
    match &mut cache.state {
        None => None,
        Some(slot) => { slot.pos += 1; None }
    }
}
pub fn relay<I: Iterator, const N: usize>(cache: &mut Cache<I, N>) -> Option<[I::Item; N]> {
    visit(cache)
}
pub fn noncopy<const N: usize>(cache: &mut Cache<std::vec::IntoIter<Vec<u8>>, N>) -> Option<[Vec<u8>; N]> {
    visit(cache)
}
pub fn swap_alias<I: Iterator, const N: usize>(cache: &mut Cache<I, N>) -> Option<[I::Item; N]> {
    match &mut cache.state {
        None => None,
        Some(slot) => { let alias = slot; alias.pos += 1; None }
    }
}
pub fn capture_slot<I: Iterator, const N: usize>(cache: &mut Cache<I, N>) -> Option<[I::Item; N]> {
    match &mut cache.state {
        None => None,
        Some(slot) => { cache.iter.next().map(|_| slot.pos += 1); None }
    }
}
pub fn maparr_caller() -> u64 { maparr::<2>([4, 5])[1] }
pub fn reuse<const N: usize>(a: [u64; N]) -> u64 {
    let b = a.map(|x| x + 1);
    if N == 0 { 0 } else { a[0] + b[0] }
}
pub fn reuse_local<const N: usize>() -> u64 {
    let a = [1u64; N];
    let b = a.map(|x| x + 1);
    if N == 0 { 0 } else { a[0] + b[0] }
}
pub fn map_count<const N: usize>(a: [u64; N], counter: &mut u64) -> [u64; N] {
    a.map(|x| { *counter += 1; x + 1 })
}
pub fn from_fn_count<const N: usize>(counter: &mut u64) -> [u64; N] {
    std::array::from_fn(|i| { *counter += 1; i as u64 + 10 })
}
pub fn lengths<const N: usize>(a: [Vec<u8>; N]) -> [u64; N] {
    a.map(|v| v.len() as u64)
}
pub fn boxes<const N: usize>(a: [u64; N]) -> [Vec<u64>; N] {
    a.map(|x| vec![x])
}
pub fn plus_seven(x: u64) -> u64 { x + 7 }
pub fn idx_plus(x: usize) -> u64 { x as u64 + 4 }
pub fn from_fp<const N: usize>() -> [u64; N] { std::array::from_fn(idx_plus) }
pub fn map_fp<const N: usize>(a: [u64; N]) -> [u64; N] { a.map(plus_seven) }
pub fn effectful_fn<const N: usize>(a: [u64; N], count: &mut u64) -> [u64; N] {
    a.map({ *count += 1; plus_seven })
}
pub fn capture<const N: usize>(a: [u64; N], x: Vec<u8>) -> [u64; N] {
    a.map(|v| v + x.len() as u64)
}
pub fn capture_move<const N: usize>(a: [u64; N], x: Vec<u8>) -> [u64; N] {
    let f = move |v| v + x.len() as u64;
    a.map(f)
}
pub fn map_ref<const N: usize>(a: &[u64; N]) -> [u64; N] { a.map(|x| x + 1) }
pub fn map_ref_gen<T: Copy, const N: usize>(a: &[T; N]) -> [T; N] { a.map(|x| x) }
pub fn copy_out<const N: usize>(a: &[u64; N]) -> [u64; N] { *a }
pub fn copy_gen<T: Copy, const N: usize>(a: &[T; N]) -> [T; N] { *a }
pub fn copy_gen_caller() -> u64 { copy_gen::<u64, 2>(&[4, 5])[1] }
pub fn replace<const N: usize>(a: &mut [u64; N]) {
    *a = (*a).map(|x| x + 1);
}
pub fn replace_caller() -> u64 {
    let mut a = [4, 5];
    replace(&mut a);
    a[0] + 10 * a[1]
}
pub fn replace_owned<const N: usize>(a: &mut [Vec<u64>; N], values: [Vec<u64>; N]) {
    *a = values;
}
pub fn write<const N: usize>(a: &mut [u64; N]) {
    (*a)[0] = 29;
    (*a)[1] += 3;
}
pub fn reborrow<const N: usize>(a: &mut [u64; N]) -> u64 {
    let before = *a;
    write(&mut *a);
    before[0] + before[1]
}
pub fn reborrow_caller() -> u64 {
    let mut a = [4, 5];
    reborrow(&mut a) + a[0] + a[1]
}
#[derive(Copy, Clone)]
pub struct Loan<'a>(pub &'a u64);
pub fn map_struct_loan<'a, const N: usize>(a: [Loan<'a>; N]) -> [u64; N] { a.map(|x| *x.0) }
pub fn reuse_loan<'a, const N: usize>(a: [Loan<'a>; N]) -> u64 {
    let b = a.map(|x| *x.0 + 1);
    if N == 0 { 0 } else { *a[0].0 + b[0] }
}
#[derive(Clone)]
pub struct LoanS<'a>(pub &'a String);
pub fn map_string_loan<'a, const N: usize>(a: [LoanS<'a>; N]) -> [u64; N] { a.map(|x| x.0.len() as u64) }
pub fn map_borrowed<'a, const N: usize>(a: [&'a u64; N]) -> [u64; N] { a.map(|x| *x) }
#[derive(Copy, Clone)]
pub struct LoanC<'a>(pub &'a Cell<u64>);
pub fn map_cell<'a, const N: usize>(a: [LoanC<'a>; N]) -> [u64; N] { a.map(|x| x.0.get()) }
pub fn show_nested<const N: usize>(x: [[u64; N]; N]) -> String { format!("{x:?}") }
pub fn show_pair() -> String { show_nested([[1, 2], [3, 4]]) }
'''

STANDALONE_ORACLE_MAIN = r'''
fn main() {
    println!("nested:{}", show_pair());
    println!("empty:{}", show_nested::<0>([]));
    println!("s0len:{}", storage::<0>().len());
    println!("s3len:{}", storage::<3>().len());
    println!("s3first:{}", storage::<3>()[0]);
    println!("s3last:{}", storage::<3>()[2]);
    println!("fs0:{}", fill_sum::<0>(9));
    println!("fs3:{}", fill_sum::<3>(9));
    println!("fs4:{}", fill_sum::<4>(7));
    println!("c0:{}", use_zero());
    println!("c3:{}", use_three());
    println!("identcaller:{}", ident_caller());
    println!("twice:{}:{}", twice([3, 7]).0, twice([3, 7]).1);
    println!("separate:{}", separate([3, 7]));
    println!("bump0:{}", bump::<0>([]).len());
    println!("bump3:{}", bump::<3>([4, 5, 6])[0]);
    println!("mapcaller:{}", maparr_caller());
    println!("unpack:{}", unpack_pair());
    let mut cache = Cache { iter: 0..1u64, state: Some(Slot { values: [2, 3], pos: 4 }) };
    let result = relay(&mut cache);
    println!("pos:{}:{}", result.is_none(), cache.state.unwrap().pos);
    println!("reuse:{}", reuse::<3>([4, 5, 6]));
    println!("reuse0:{}", reuse::<0>([]));
    println!("reuselocal:{}", reuse_local::<3>());
    let mut mc = 10;
    let mapped_count = map_count::<3>([1, 2, 3], &mut mc);
    println!("mc:{}:{}:{}", mapped_count[0], mapped_count[2], mc);
    let mut mc0 = 20;
    let mapped_count0 = map_count::<0>([], &mut mc0);
    println!("mc0:{}:{}", mapped_count0.len(), mc0);
    let mut fc = 30;
    let built = from_fn_count::<3>(&mut fc);
    println!("fc:{}:{}:{}:{}", built[0], built[1], built[2], fc);
    let mut fc0 = 40;
    let built0 = from_fn_count::<0>(&mut fc0);
    println!("fc0:{}:{}", built0.len(), fc0);
    let lens = lengths::<3>([vec![1], vec![1, 2], vec![]]);
    println!("lens:{}:{}:{}", lens[0], lens[1], lens[2]);
    let nested = boxes::<3>([4, 5, 6]);
    println!("boxes:{}:{}", nested[0][0], nested[2][0]);
    let fp = map_fp::<3>([1, 2, 3]);
    println!("fp:{}:{}", fp[0], fp[2]);
    let fromfp = from_fp::<3>();
    println!("fromfp:{}:{}", fromfp[0], fromfp[2]);
    let cap = capture::<3>([1, 2, 3], vec![9, 8]);
    println!("cap:{}:{}", cap[0], cap[2]);
    println!("mapref:{}", map_ref::<2>(&[4, 5])[1]);
    println!("maprefgen:{}", map_ref_gen::<u64, 2>(&[4, 5])[1]);
    println!("copyout:{}", copy_out::<2>(&[4, 5])[1]);
    println!("copygen:{}", copy_gen::<u64, 2>(&[4, 5])[1]);
    println!("copygencaller:{}", copy_gen_caller());
    println!("replaced:{}", replace_caller());
    let mut a = [4, 5];
    let before = reborrow(&mut a);
    println!("writes:{}:{}:{}", before, a[0], a[1]);
    println!("reborrow:{}", reborrow_caller());
    let lx = 7;
    let ly = 9;
    let loans = map_struct_loan::<2>([Loan(&lx), Loan(&ly)]);
    println!("loans:{}:{}", loans[0], loans[1]);
    let sx = "abcd".to_string();
    let sy = "xy".to_string();
    let sloans = map_string_loan::<2>([LoanS(&sx), LoanS(&sy)]);
    println!("sloans:{}:{}", sloans[0], sloans[1]);
    println!("reuseloan:{}", reuse_loan::<2>([Loan(&lx), Loan(&ly)]));
}
'''

PREFIX_SOURCE = r'''
use std::mem::MaybeUninit;
pub struct Prefix<T, const N: usize> { slots: [MaybeUninit<T>; N], used: usize }

unsafe fn initialized<T>(slice: &mut [MaybeUninit<T>]) -> &mut [T] {
    unsafe { &mut *(slice as *mut [MaybeUninit<T>] as *mut [T]) }
}
impl<T, const N: usize> AsMut<[T]> for Prefix<T, N> {
    fn as_mut(&mut self) -> &mut [T] {
        let start = &mut self.slots[..self.used];
        unsafe { initialized(start) }
    }
}
impl<T, const N: usize> Drop for Prefix<T, N> {
    fn drop(&mut self) {
        unsafe { std::ptr::drop_in_place(self.as_mut()) }
    }
}
pub fn empty<T, const N: usize>() {
    let _prefix: Prefix<T, N> = Prefix { slots: [(); N].map(|_| MaybeUninit::uninit()), used: 0 };
}
pub fn noncopy<const N: usize>() { empty::<String, N>(); }
'''

REAL_ORACLE = r'''
extern crate alloc;
use itertools::Itertools;
#[path = "__SIZE_HINT__"]
mod size_hint;
#[path = "__LAZY_BUFFER__"]
mod lazy_buffer;
mod windows {
    include!("__ARRAY_IMPL__");

    #[derive(Copy)]
    struct Tick(u64);
    impl Clone for Tick {
        fn clone(&self) -> Self { Tick(self.0 + 100) }
    }

    pub fn circular<const N: usize>(n: u64) {
        for skip in [0, 1] {
            let mut cursor = array_windows::<_, N>((0..n).map(Tick));
            if skip == 1 { let _ = cursor.next(); }
            let mut step = 0u64;
            let total = cursor.fold(17u64, |acc, window| {
                step += 1;
                acc * 3 + step + window.iter().map(|t| t.0).sum::<u64>()
            });
            println!("fold{N}_{n}_{skip}:{total}");
        }
        let mut linear = array_windows::<_, N>((0..n).map(Tick));
        let mut it = circular_array_windows::<_, N>((0..n).map(Tick));
        for step in 0..n + 2 {
            let window = it.next();
            let values = |a: &[Tick; N]| a.iter().map(|t| t.0).collect::<Vec<_>>();
            let plain = linear.next();
            print!("linear{N}_{n}_{step}:{}", plain.as_ref().map_or("none".into(), |a| format!("{:?}", values(a))));
            if let Some(inner) = &linear.inner {
                print!(":{}:{:?}", inner.window_start, values(&inner.window));
            }
            println!();
            print!("round{N}_{n}_{step}:{}", window.as_ref().map_or("none".into(), |a| format!("{:?}", values(a))));
            if let Some(inner) = &it.inner {
                print!(":{}:{}:{:?}:{:?}", inner.prefix_pos, inner.arraywin.window_start,
                       values(&inner.prefix), values(&inner.arraywin.window));
            }
            println!();
        }
    }

    pub fn probe() {
        let mut ring = ArrayWindowsInner { window: [1usize, 2, 3], window_start: 1 };
        let made = ring.make_window();
        println!("made:{}:{}:{}", made[0], made[1], made[2]);
        ring.add_to_buffer(9);
        ring.add_to_buffer(8);
        let [a, b, c] = ring.window;
        println!("ring2:{a}:{b}:{c}:{}", ring.window_start);
        let text = ArrayWindowsInner {
            window: ["a".to_string(), "bb".to_string(), "ccc".to_string()],
            window_start: 2,
        };
        let [a, b, c] = text.make_window();
        println!("textwindow:{a}:{b}:{c}");
    }
}
fn opt(x: Option<usize>) -> String { x.map(|v| v.to_string()).unwrap_or_else(|| "none".into()) }
fn aw<const N: usize>(n: u64, label: &str) {
    let mut cursor = 0..n;
    let next = cursor.next_array::<N>();
    let exact = (0..n).collect_array::<N>();
    println!("prefix{label}_{n}:{next:?}:{}:{exact:?}", cursor.start);
    let it = (0..n).array_windows::<N>();
    let h = it.size_hint();
    println!("aw{label}_{n}:{}:{}", h.0, opt(h.1));
}
fn cwr<const K: usize>(n: u64, label: &str) {
    let it = (0..n).array_combinations_with_replacement::<K>();
    let h = it.size_hint();
    println!("cwrh{label}_{n}:{}:{}", h.0, opt(h.1));
    println!("cwrc{label}_{n}:{}", it.count());
}
fn main() {
    for n in [0, 1, 2, 4] {
        aw::<0>(n, "0"); aw::<1>(n, "1"); aw::<2>(n, "2"); aw::<3>(n, "3"); aw::<5>(n, "5");
    }
    for n in [0, 1, 3, 4] {
        cwr::<0>(n, "0"); cwr::<1>(n, "1"); cwr::<2>(n, "2"); cwr::<3>(n, "3");
    }
    windows::probe();
    for n in [0, 1, 2, 4, 6] {
        windows::circular::<0>(n);
        windows::circular::<1>(n);
        windows::circular::<3>(n);
        windows::circular::<5>(n);
    }
    let mut pool = lazy_buffer::LazyBuffer::new(0usize..5);
    pool.prefill(3);
    let got = pool.get_array([2, 0, 1]);
    println!("gotarray:{}:{}:{}", got[0], got[1], got[2]);
    let mut ac2 = (0..4).array_combinations::<2>();
    for i in 0..7 {
        if let Some(v) = ac2.next() {
            println!("ac2_{i}:{}:{}", v[0], v[1]);
        } else {
            println!("ac2_{i}:none");
        }
    }
    let mut ac0 = (0..4).array_combinations::<0>();
    for i in 0..2 {
        if let Some(v) = ac0.next() {
            println!("ac0_{i}:{}", v.len());
        } else {
            println!("ac0_{i}:none");
        }
    }
}
'''


def installed():
    return (
        shutil.which("rustup")
        and shutil.which("blood")
        and TOOLCHAIN in subprocess.check_output(["rustup", "toolchain", "list"], text=True)
    )


def blood_env():
    return {**os.environ, "BLOOD_NO_VERDICT_CACHE": "1"}


def parse_oracle(output):
    return dict(line.split(":", 1) for line in output.splitlines())


def opt_u64(text):
    return "Option<u64>.None" if text == "none" else f"Option<u64>.Some({text})"


@unittest.skipUnless(installed(), "requires Blood and the pinned rustc-dev nightly")
class ConstParamArrays(unittest.TestCase):
    def test_symbolic_array_vec_embedding_and_effects(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            oracle_source = root / "oracle.rs"
            oracle_source.write_text(STANDALONE_SOURCE + STANDALONE_ORACLE_MAIN)
            oracle = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2021", oracle_source, "-o", root / "oracle"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle.returncode, 0, oracle.stdout + oracle.stderr)
            oracle_run = subprocess.run([root / "oracle"], capture_output=True, text=True)
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            expected = parse_oracle(oracle_run.stdout)

            source = root / "arrays.rs"
            source.write_text(STANDALONE_SOURCE)
            port = root / "port"
            translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in [
                "storage", "fill_sum", "counted", "use_zero", "use_three", "ident", "ident_caller", "bump",
                "twice", "separate",
                "unpack", "unpack_pair", "visit", "relay",
                "write", "reborrow", "reborrow_caller", "replace", "replace_caller",
                "maparr", "maparr_caller", "reuse", "reuse_local", "map_count", "from_fn_count", "lengths", "boxes", "plus_seven",
                "map_fp", "idx_plus", "from_fp", "capture", "map_ref", "map_ref_gen", "copy_out", "copy_gen", "copy_gen_caller", "map_struct_loan", "reuse_loan", "map_string_loan",
            ]:
                self.assertIsNone(items[name]["todo"], name)
            self.assertEqual(items["capture_move"]["todo"], "escaping closure")
            self.assertEqual(items["effectful_fn"]["todo"], "effectful array callback")
            self.assertEqual(items["effectful_unpack"]["todo"], "effectful array callback")
            for rejected in ("swap_alias", "capture_slot"):
                self.assertEqual(items[rejected]["todo"], "unsafe Option::as_mut alias use")
            self.assertIsNotNone(items["noncopy"]["todo"])
            self.assertEqual(items["map_borrowed"]["todo"], "borrowed symbolic array element")
            self.assertEqual(items["map_cell"]["todo"], "unsupported item LoanC")
            self.assertIsNone(items["show_nested"]["todo"])
            self.assertIsNone(items["show_pair"]["todo"])
            self.assertEqual(items["replace_owned"]["todo"], "symbolic array assignment")

            test = port / "const_arrays_test.blood"
            test.write_text(
                "namespace baport\n\n"
                "struct K0 {}\nimpl BaConst_usize for K0 { fn value() -> u64 { 0 } }\n"
                "struct K2 {}\nimpl BaConst_usize for K2 { fn value() -> u64 { 2 } }\n"
                "struct K3 {}\nimpl BaConst_usize for K3 { fn value() -> u64 { 3 } }\n"
                "struct K4 {}\nimpl BaConst_usize for K4 { fn value() -> u64 { 4 } }\n\n"
                "struct Counter {}\nimpl BaTrait_std_iter_Iterator<u64> for Counter {}\n"
                'test "symbolic arrays are length witness vectors" {\n'
                f"    assert unpack_pair() == {expected['unpack']}\n"
                f"    assert unpack<K2>(move [.Some(5u64), .Some(9u64)])[1] == {expected['unpack']}\n"
                "    let cache = Cache<Counter, K2, u64> { iter: Counter {}, "
                "state: .Some(Slot<u64, K2> { values: [2, 3], pos: 4 }) }\n"
                f"    assert relay<u64, Counter, K2>(mut cache).is_none() == {expected['pos'].split(':')[0]}\n"
                f"    assert match cache.state {{ .Some(s) => s.pos == {expected['pos'].split(':')[1]}, .None => false }}\n"
                f"    assert show_nested<K0>(move []) == {json.dumps(expected['empty'])}\n"
                f"    assert show_nested<K2>(move [[1u64, 2u64], [3u64, 4u64]]) == {json.dumps(expected['nested'])}\n"
                f"    assert show_nested__2([[1u64, 2u64], [3u64, 4u64]]) == {json.dumps(expected['nested'])}\n"
                f"    assert show_pair() == {json.dumps(expected['nested'])}\n"
                f"    assert storage<K0>().len() == {expected['s0len']}\n"
                "    let stored = storage<K3>()\n"
                f"    assert stored.len() == {expected['s3len']}\n"
                f"    assert stored[0] == {expected['s3first']}\n"
                f"    assert stored[2] == {expected['s3last']}\n"
                f"    assert fill_sum<K0>(9) == {expected['fs0']}\n"
                f"    assert fill_sum<K3>(9) == {expected['fs3']}\n"
                f"    assert fill_sum<K4>(7) == {expected['fs4']}\n"
                "    let counter0 = 0\n"
                f"    assert counted<K0>(mut counter0) == {expected['c0']}\n"
                "    assert counter0 == 1\n"
                "    let counter3 = 0\n"
                f"    assert counted<K3>(mut counter3) == {expected['c3']}\n"
                "    assert counter3 == 1\n"
                f"    assert use_zero() == {expected['c0']}\n"
                f"    assert use_three() == {expected['c3']}\n"
                "    let fixed0 = 0\n"
                "    let fixed3 = 0\n"
                f"    assert counted__0(mut fixed0) == {expected['c0']}\n"
                f"    assert counted__3(mut fixed3) == {expected['c3']}\n"
                "    assert fixed0 == 1 && fixed3 == 1\n"
                "    let identity = ident<u64, K2>(move [4, 5])\n"
                "    assert identity.len() == 2\n"
                f"    assert identity[0] + identity[1] == {expected['identcaller']}\n"
                "    let fixed = ident__u64_2([4u64, 5u64])\n"
                "    assert fixed[0] == identity[0] && fixed[1] == identity[1]\n"
                f"    assert ident_caller() == {expected['identcaller']}\n"
                "    let (left, right) = twice<u64, K2>(move [3, 7])\n"
                f"    assert left == {expected['twice'].split(':')[0]} && right == {expected['twice'].split(':')[1]}\n"
                f"    assert separate<K2>(move [3, 7]) == {expected['separate']}\n"
                "    let bumped0 = bump<K0>(move [])\n"
                f"    assert bumped0.len() == {expected['bump0']}\n"
                "    let bumped3 = bump<K3>(move [4, 5, 6])\n"
                f"    assert bumped3[0] == {expected['bump3']}\n"
                "    let mapped = maparr<K3>(move [1, 2, 3])\n"
                "    assert mapped.len() == 3\n"
                "    assert mapped[0] == 2\n"
                "    assert mapped[2] == 4\n"
                "    let empty_mapped = maparr<K0>(move [])\n"
                "    assert empty_mapped.len() == 0\n"
                f"    assert maparr_caller() == {expected['mapcaller']}\n"
                f"    assert maparr__2([4u64, 5u64])[1] == {expected['mapcaller']}\n"
                f"    assert reuse<K3>(move [4, 5, 6]) == {expected['reuse']}\n"
                f"    assert reuse<K0>(move []) == {expected['reuse0']}\n"
                f"    assert reuse_local<K3>() == {expected['reuselocal']}\n"
                "    let mc = 10\n"
                "    let mapped_count = map_count<K3>(move [1, 2, 3], mut mc)\n"
                f"    assert mapped_count[0] == {expected['mc'].split(':')[0]}\n"
                f"    assert mapped_count[2] == {expected['mc'].split(':')[1]}\n"
                f"    assert mc == {expected['mc'].split(':')[2]}\n"
                "    let mc0 = 20\n"
                "    let mapped_count0 = map_count<K0>(move [], mut mc0)\n"
                f"    assert mapped_count0.len() == {expected['mc0'].split(':')[0]}\n"
                f"    assert mc0 == {expected['mc0'].split(':')[1]}\n"
                "    let fc = 30\n"
                "    let built = from_fn_count<K3>(mut fc)\n"
                f"    assert built[0] == {expected['fc'].split(':')[0]}\n"
                f"    assert built[1] == {expected['fc'].split(':')[1]}\n"
                f"    assert built[2] == {expected['fc'].split(':')[2]}\n"
                f"    assert fc == {expected['fc'].split(':')[3]}\n"
                "    let fc0 = 40\n"
                "    let built0 = from_fn_count<K0>(mut fc0)\n"
                f"    assert built0.len() == {expected['fc0'].split(':')[0]}\n"
                f"    assert fc0 == {expected['fc0'].split(':')[1]}\n"
                "    let lens = lengths<K3>(move [[1], [1, 2], []])\n"
                f"    assert lens[0] == {expected['lens'].split(':')[0]}\n"
                f"    assert lens[1] == {expected['lens'].split(':')[1]}\n"
                f"    assert lens[2] == {expected['lens'].split(':')[2]}\n"
                "    let nested = boxes<K3>(move [4, 5, 6])\n"
                f"    assert nested[0][0] == {expected['boxes'].split(':')[0]}\n"
                f"    assert nested[2][0] == {expected['boxes'].split(':')[1]}\n"
                "    let fp = map_fp<K3>(move [1, 2, 3])\n"
                f"    assert fp[0] == {expected['fp'].split(':')[0]}\n"
                f"    assert fp[2] == {expected['fp'].split(':')[1]}\n"
                "    let fromfp = from_fp<K3>()\n"
                f"    assert fromfp[0] == {expected['fromfp'].split(':')[0]}\n"
                f"    assert fromfp[2] == {expected['fromfp'].split(':')[1]}\n"
                "    let cap = capture<K3>(move [1, 2, 3], move [9, 8])\n"
                f"    assert cap[0] == {expected['cap'].split(':')[0]}\n"
                f"    assert cap[2] == {expected['cap'].split(':')[1]}\n"
                f"    assert map_ref<K2>([4, 5])[1] == {expected['mapref']}\n"
                f"    assert map_ref_gen<u64, K2>([4, 5])[1] == {expected['maprefgen']}\n"
                f"    assert copy_out<K2>([4, 5])[1] == {expected['copyout']}\n"
                f"    assert copy_gen<u64, K2>([4, 5])[1] == {expected['copygen']}\n"
                f"    assert copy_gen_caller() == {expected['copygencaller']}\n"
                f"    assert copy_gen__u64_2([4u64, 5u64])[1] == {expected['copygencaller']}\n"
                "    let original: Vec<u64> = [4, 5]\n"
                f"    assert reborrow<K2>(mut original) == {expected['writes'].split(':')[0]}\n"
                f"    assert original[0] == {expected['writes'].split(':')[1]}\n"
                f"    assert original[1] == {expected['writes'].split(':')[2]}\n"
                "    let other: Vec<u64> = [4, 5]\n"
                "    write<K2>(mut other)\n"
                "    assert original[0] == other[0] && original[1] == other[1]\n"
                "    let concrete: [u64; 2] = [4, 5]\n"
                "    let previous = reborrow__2(mut concrete)\n"
                f"    assert previous + concrete[0] + concrete[1] == {expected['reborrow']}\n"
                f"    assert reborrow_caller() == {expected['reborrow']}\n"
                "    let empty: Vec<u64> = []\n"
                "    replace<K0>(mut empty)\n"
                "    assert empty.len() == 0\n"
                "    let target: Vec<u64> = [4, 5]\n"
                "    replace<K2>(mut target)\n"
                f"    assert target[0] + 10 * target[1] == {expected['replaced']}\n"
                "    let fixed_target: [u64; 2] = [4, 5]\n"
                "    replace__2(mut fixed_target)\n"
                f"    assert fixed_target[0] + 10 * fixed_target[1] == {expected['replaced']}\n"
                f"    assert replace_caller() == {expected['replaced']}\n"
                "    let loans = map_struct_loan<K2>(move [Loan { field0: 7 }, Loan { field0: 9 }])\n"
                f"    assert loans[0] == {expected['loans'].split(':')[0]}\n"
                f"    assert loans[1] == {expected['loans'].split(':')[1]}\n"
                "    let sloans = map_string_loan<K2>(move [LoanS { field0: \"abcd\" }, LoanS { field0: \"xy\" }])\n"
                f"    assert sloans[0] == {expected['sloans'].split(':')[0]}\n"
                f"    assert sloans[1] == {expected['sloans'].split(':')[1]}\n"
                f"    assert reuse_loan<K2>(move [Loan {{ field0: 7 }}, Loan {{ field0: 9 }}]) == {expected['reuseloan']}\n"
                "}\n"
            )
            env = blood_env()
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=1 executed=1 passed=1 failed=0 skipped=0 refused=0", native.stdout)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])

    def test_count_min_sketch_debug(self):
        checkout = Path(os.environ.get("BA_ALGORITHMS_CHECKOUT", ROOT.parent / "clones" / "Rust"))
        source = checkout / "src/data_structures/probabilistic/count_min_sketch.rs"
        if not source.is_file():
            self.skipTest("requires TheAlgorithms/Rust")
        caller = """
pub fn display_pair(sketch: &HashCountMinSketch<u8, 3, 2>) -> String {
    format!("{sketch:?}")
}
"""
        main = """
fn main() {
    for start in [0usize, 7, 99, 10000] {
        let mut sketch = HashCountMinSketch::default();
        sketch.counts = std::array::from_fn(|y| std::array::from_fn(|x| start + 3 * y + x));
        println!("{}", display_pair(&sketch));
    }
}
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fixture = root / "sketch.rs"
            fixture.write_text(source.read_text() + caller)
            port = root / "port"
            subprocess.run([*CLI, fixture, port], check=True, stdout=subprocess.DEVNULL)
            oracle = root / "oracle.rs"
            oracle.write_text(fixture.read_text() + main)
            subprocess.run(
                ["rustup", "run", TOOLCHAIN, "rustc", "--edition=2024", oracle, "-o", root / "oracle"],
                check=True,
            )
            expected = subprocess.check_output([root / "oracle"], text=True).splitlines()
            formatter = "HashCountMinSketch_Item__WIDTH__DEPTH__fmt_debug"
            cases = ["namespace baport"]
            for start, text in zip((0, 7, 99, 10000), expected, strict=True):
                rows = [[start + 3 * y + x for x in range(3)] for y in range(2)]
                # Debug reads only the counts. The hash states are inert in this test.
                cases.append(f"""
test "formatter at {start}" {{
    let sketch = HashCountMinSketch<u8, BaConst_usize_3, BaConst_usize_2> {{
        phantom: (),
        counts: {rows},
        hashers: [Ext_std__hash__RandomState {{ k0: 0, k1: 0 }},
                  Ext_std__hash__RandomState {{ k0: 1, k1: 1 }}]
    }}
    assert {formatter}<u8, BaConst_usize_3, BaConst_usize_2>(sketch) == {json.dumps(text)}
    assert {formatter}__u8_3_2(sketch) == {json.dumps(text)}
    assert display_pair(sketch) == {json.dumps(text)}
}}
""")
            (port / "sketch_test.blood").write_text("\n".join(cases))
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port, capture_output=True, text=True, env=blood_env(),
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            verdict = json.loads(check.stdout)
            self.assertTrue(verdict["ok"])
            self.assertEqual(verdict["diagnostics"], [])
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native-db"],
                cwd=port, capture_output=True, text=True, env=blood_env(),
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("picked=4 executed=4 passed=4 failed=0 skipped=0 refused=0", native.stdout)

    def test_fuse_dynamic_calls_and_owned_field_folds(self):
        source_text = r"""
pub trait Pull: Iterator {
    fn read(&mut self) -> Option<Self::Item> { self.next() }
}
impl<I: Iterator> Pull for I {}
pub fn first<I: Pull>(it: &mut I) -> Option<I::Item> { it.read() }
pub fn poll<I: Iterator>(it: &mut std::iter::Fuse<I>) -> Option<I::Item> { first(it) }
pub struct Wrapper<I> { cursor: std::iter::Fuse<I>, value: u64 }
impl<I: Iterator<Item = u64>> Wrapper<I> {
    pub fn reduce(mut self, init: u64) -> u64 {
        self.value += 1;
        self.cursor.fold(init, |acc, item| acc + item)
    }
    pub fn capture(mut self, init: u64) -> u64 {
        self.value += 1;
        self.cursor.fold(init, |acc, item| { self.value += item; acc + self.value })
    }
}
"""
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "extension.rs"
            for name, body in [
                ("default", ""),
                ("override", "fn read(&mut self) -> Option<Self::Item> { None }"),
            ]:
                with self.subTest(name=name):
                    source.write_text(source_text.replace("for I {}", "for I { " + body + " }"))
                    port = root / name
                    translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
                    self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
                    report = json.loads((port / "translation.json").read_text())
                    todo = {item["name"]: item["todo"] for item in report["functions"]}
                    self.assertIsNone(todo["first"])
                    self.assertIsNotNone(todo["poll"])
                    self.assertIsNone(todo["Wrapper_I__reduce"])
                    self.assertIsNotNone(todo["Wrapper_I__capture"])
                    self.assertIn("BaTrait_Pull.read(mut it)", (port / "port.blood").read_text())
                    check = subprocess.run(["blood", "check", "--all-errors"], cwd=port, capture_output=True, text=True)
                    self.assertEqual(check.returncode, 0, check.stdout + check.stderr)

    def test_initialized_prefix_drop_requires_copy_and_pure_conversion(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "prefix.rs"
            for name, program in [
                ("plain", PREFIX_SOURCE),
                ("drop_effect", PREFIX_SOURCE.replace("unsafe { std::ptr", "assert!(self.used > 0); unsafe { std::ptr")),
                ("view_effect", PREFIX_SOURCE.replace("let start =", "assert!(self.used > 0); let start =")),
                ("cast_effect", PREFIX_SOURCE.replace("unsafe { &mut", "assert!(!slice.is_empty()); unsafe { &mut")),
            ]:
                with self.subTest(name=name):
                    source.write_text(program)
                    port = root / name
                    translated = subprocess.run([*CLI, source, port], capture_output=True, text=True)
                    self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
                    report = json.loads((port / "translation.json").read_text())
                    todo = {item["name"]: item["todo"] for item in report["functions"]}
                    self.assertIsNotNone(todo["noncopy"])
                    for function in ("Prefix_T__N__drop", "empty"):
                        self.assertEqual(todo[function] is None, name == "plain", todo)
                    if name == "plain":
                        code = (port / "port.blood").read_text()
                        self.assertIn("assert this.used <= this.slots.len()", code)
                        self.assertIn("defer Prefix_T__N__drop(mut _prefix)", code)
                        check = subprocess.run(["blood", "check", "--all-errors"], cwd=port, capture_output=True, text=True)
                        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)

    @unittest.skipUnless((CHECKOUT / "Cargo.toml").is_file(), "requires the pinned itertools checkout")
    def test_itertools_array_constructors_size_hints_and_ring(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "oracle/src").mkdir(parents=True)
            (root / "oracle/Cargo.toml").write_text(
                '[package]\nname="array-oracle"\nversion="0.1.0"\nedition="2021"\n'
                '[dependencies]\n'
                f'itertools={{ path={json.dumps(str(CHECKOUT.resolve()))} }}\n'
            )
            oracle = REAL_ORACLE
            for module in ("size_hint", "lazy_buffer", "array_impl"):
                source = CHECKOUT.resolve() / "src" / f"{module}.rs"
                oracle = oracle.replace(f'"__{module.upper()}__"', json.dumps(source.as_posix(), ensure_ascii=False))
            (root / "oracle/src/main.rs").write_text(oracle)
            oracle_run = subprocess.run(
                ["rustup", "run", TOOLCHAIN, "cargo", "run", "--quiet", "--offline"],
                cwd=root / "oracle",
                capture_output=True,
                text=True,
            )
            self.assertEqual(oracle_run.returncode, 0, oracle_run.stdout + oracle_run.stderr)
            oracle_rows = {}
            for line in oracle_run.stdout.splitlines():
                key, *values = line.split(":")
                oracle_rows[key] = values

            port = root / "port"
            translated = subprocess.run([*CLI, CHECKOUT / "Cargo.toml", port], capture_output=True, text=True)
            self.assertEqual(translated.returncode, 0, translated.stdout + translated.stderr)
            report = json.loads((port / "translation.json").read_text())
            items = {item["rust"]: item for item in report["functions"]}
            for name in [
                "<next_array::ArrayBuilder<T, N> as std::ops::Drop>::drop",
                "next_array::next_array",
                "Itertools::next_array",
                "Itertools::collect_array",
                "array_impl::ArrayWindowsInner::<T, N>::new",
                "array_impl::ArrayWindowsInner::<T, N>::add_to_buffer",
                "array_impl::ArrayWindowsInner::<T, N>::make_window",
                "lazy_buffer::LazyBuffer::<I>::get_array",
                "<[usize; K] as combinations::PoolIndex<T>>::extract_item",
                "combinations::array_combinations",
                "Itertools::array_combinations",
                "<array_impl::ArrayWindows<I, N> as std::iter::Iterator>::next",
                "<array_impl::ArrayWindows<I, N> as std::iter::Iterator>::fold",
                "<array_impl::ArrayWindows<I, N> as std::iter::Iterator>::size_hint",
                "array_impl::array_windows",
                "array_impl::circular_array_windows",
                "<array_impl::CircularArrayWindows<I, N> as std::iter::Iterator>::next",
                "combinations_with_replacement::array_combinations_with_replacement",
                "Itertools::array_windows",
                "Itertools::circular_array_windows",
                "Itertools::array_combinations_with_replacement",
            ]:
                self.assertIsNone(items[name]["todo"], name)

            nums = r'''
struct Nums { index: u64, end: u64 }

impl BaTrait_std_iter_Iterator<u64> for Nums {
    fn all_G(mut arg0: Self, arg1: (move u64) -> bool) -> bool {
        let acc: bool = true
        while arg0.index < arg0.end {
            let item = arg0.index
            arg0.index += 1
            if !arg1(item) { acc = false
            break }
        }
        acc
    }
    fn count(move arg0: Self) -> u64 { arg0.end - arg0.index }
    fn item_clone(arg0: u64) -> u64 { arg0 }
    fn item_eq(a: u64, b: u64) -> bool { a == b }
    fn item_ne(a: u64, b: u64) -> bool { a != b }
    fn item_cmp(arg0: u64, arg1: u64) -> Ext_std__cmp__Ordering {
        if arg0 < arg1 { Ext_std__cmp__Ordering.Less } else if arg0 == arg1 { Ext_std__cmp__Ordering.Equal } else { Ext_std__cmp__Ordering.Greater }
    }
    fn item_collect_Vec_Self_Item_(move arg0: Self) -> Vec<u64> {
        let out: Vec<u64> = []
        while arg0.index < arg0.end {
            out.push(arg0.index)
            arg0.index += 1
        }
        out
    }
    fn item_lt(arg0: u64, arg1: u64) -> bool { arg0 < arg1 }
    fn last(move arg0: Self) -> Option<u64> {
        if arg0.index < arg0.end { .Some(arg0.end - 1) } else { .None }
    }
    fn next(mut arg0: Self) -> Option<u64> {
        if arg0.index < arg0.end {
            let item = arg0.index
            arg0.index += 1
            .Some(item)
        } else { .None }
    }
    fn nth(mut arg0: Self, move arg1: u64) -> Option<u64> {
        if arg0.index + arg1 < arg0.end {
            arg0.index += arg1 + 1
            .Some(arg0.index - 1)
        } else {
            arg0.index = arg0.end
            .None
        }
    }
    fn size_hint(arg0: Self) -> (u64, Option<u64>) { (arg0.end - arg0.index, .Some(arg0.end - arg0.index)) }
}

impl BaTrait_Itertools<u64> for Nums {}

@derive(Copy)
struct Tick { value: u64 }
impl BaTrait_std_clone_Clone for Tick {
    fn clone_op(arg0: Tick) -> Tick { Tick { value: arg0.value + 100 } }
}
struct FoldTicks { step: u64 }
impl BaFnMutVV<u64, Vec<Tick>, u64> for FoldTicks {
    fn invoke(mut this: Self, move acc: u64, move window: Vec<Tick>) -> u64 {
        this.step += 1
        let result = acc * 3 + this.step
        for t in move window { result += t.value }
        result
    }
}
struct Ticks { index: u64, end: u64 }
impl BaTrait_std_iter_Iterator<Tick> for Ticks {
    fn all_G(mut arg0: Self, arg1: (move Tick) -> bool) -> bool { loop { match BaTrait_std_iter_Iterator.next(mut arg0) { .Some(v) => { if !arg1(move v) { return false } }, .None => return true } } }

    fn item_clone(x: Tick) -> Tick { BaTrait_std_clone_Clone.clone_op(x) }
    fn item_cmp(a: Tick, b: Tick) -> Ext_std__cmp__Ordering {
        if a.value < b.value { .Less } else if a.value == b.value { .Equal } else { .Greater }
    }
    fn item_eq(a: Tick, b: Tick) -> bool { a.value == b.value }
    fn item_lt(a: Tick, b: Tick) -> bool { a.value < b.value }
    fn item_ne(a: Tick, b: Tick) -> bool { a.value != b.value }
    fn count(move it: Self) -> u64 { it.end - it.index }
    fn item_collect_Vec_Self_Item_(move it: Self) -> Vec<Tick> {
        let items: Vec<Tick> = []
        for i in it.index..it.end { items.push(Tick { value: i }) }
        items
    }
    fn last(move it: Self) -> Option<Tick> {
        if it.index < it.end { .Some(Tick { value: it.end - 1 }) } else { .None }
    }
    fn next(mut it: Self) -> Option<Tick> {
        if it.index < it.end {
            let item = Tick { value: it.index }
            it.index += 1
            .Some(item)
        } else { .None }
    }
    fn nth(mut it: Self, move n: u64) -> Option<Tick> {
        if n < it.end - it.index {
            it.index += n + 1
            .Some(Tick { value: it.index - 1 })
        } else {
            it.index = it.end
            .None
        }
    }
    fn size_hint(it: Self) -> (u64, Option<u64>) { (it.end - it.index, .Some(it.end - it.index)) }
}
'''
            lines = ["namespace baport", nums]
            for n in [0, 1, 2, 3, 5]:
                lines.append(f"struct K{n} {{}}")
                lines.append(f"impl BaConst_usize for K{n} {{ fn value() -> u64 {{ {n} }} }}")
            lines.append('test "itertools const array constructors" {')

            def nums_expr(end):
                return f"Nums {{ index: 0, end: {end} }}"

            for n in [0, 1, 2, 4]:
                for k in [0, 1, 2, 3, 5]:
                    next_array, position, exact = oracle_rows[f"prefix{k}_{n}"]
                    cursor = f"cursor_{k}_{n}"
                    lines.append(f"    let {cursor} = {nums_expr(n)}")
                    for call, expected in [
                        (f"next_array_2<u64, Nums, K{k}>(mut {cursor})", next_array),
                        (f"collect_array<u64, Nums, K{k}>(move {nums_expr(n)})", exact),
                    ]:
                        if expected == "None":
                            lines.append(f"    assert {call}.is_none()")
                        else:
                            values = json.loads(expected.removeprefix("Some(").removesuffix(")"))
                            checks = [f"a.len() == {len(values)}"]
                            checks.extend(f"a[{i}] == {v}" for i, v in enumerate(values))
                            lines.append(f"    assert match {call} {{ .Some(a) => {' && '.join(checks)}, .None => false }}")
                    lines.append(f"    assert {cursor}.index == {position}")
                    low, up = oracle_rows[f"aw{k}_{n}"]
                    local = f"aw_{k}_{n}"
                    lines.append(f"    let {local} = array_windows<u64, Nums, K{k}>(move {nums_expr(n)})")
                    lines.append(
                        f"    assert array_impl__ArrayWindows_I__N__size_hint<u64, Nums, K{k}>({local}) == ({low}, {opt_u64(up)})"
                    )
            for n in [0, 1, 3, 4]:
                for k in [0, 1, 2, 3]:
                    low, up = oracle_rows[f"cwrh{k}_{n}"]
                    count = oracle_rows[f"cwrc{k}_{n}"][0]
                    local = f"cwr_{k}_{n}"
                    lines.append(f"    let {local} = array_combinations_with_replacement<u64, Nums, K{k}>(move {nums_expr(n)})")
                    lines.append(
                        f"    assert combinations_with_replacement__CombinationsWithReplacementGeneric_I__Idx__size_hint<u64, Nums, Vec<u64>>({local}) == ({low}, {opt_u64(up)})"
                    )
                    lines.append(f"    let count_{k}_{n} = array_combinations_with_replacement<u64, Nums, K{k}>(move {nums_expr(n)})")
                    lines.append(
                        f"    assert combinations_with_replacement__CombinationsWithReplacementGeneric_I__Idx__count<u64, Nums, Vec<u64>>(move count_{k}_{n}) == {count}"
                    )

            low, up = oracle_rows["aw3_4"]
            lines.extend([
                f"    let caller_aw = array_windows_2<u64, Nums, K3>(move {nums_expr(4)})",
                f"    assert array_impl__ArrayWindows_I__N__size_hint<u64, Nums, K3>(caller_aw) == ({low}, {opt_u64(up)})",
                f"    let caller_cwr = array_combinations_with_replacement_2<u64, Nums, K2>(move {nums_expr(4)})",
                f"    assert combinations_with_replacement__CombinationsWithReplacementGeneric_I__Idx__count<u64, Nums, Vec<u64>>(move caller_cwr) == {oracle_rows['cwrc2_4'][0]}",
                f"    let ac = array_combinations<u64, Nums, K2>(move {nums_expr(4)})",
                f"    let ac_caller = array_combinations_2<u64, Nums, K2>(move {nums_expr(4)})",
                "    assert ac.indices.len() == 2",
                "    assert ac.indices[0] == 0",
                "    assert ac.indices[1] == 1",
                "    assert ac.first",
            ])
            for i in range(7):
                row = oracle_rows[f"ac2_{i}"]
                exhausted = row[0] == "none"
                matches = "false" if exhausted else f"v.len() == 2 && v[0] == {row[0]} && v[1] == {row[1]}"
                for receiver in ("ac", "ac_caller"):
                    lines.append(
                        "    assert match combinations__CombinationsGeneric_I__Idx__next__I_std__vec__Vec_usize_"
                        f"<u64, Nums>(mut {receiver}) {{ .Some(v) => {matches}, .None => {str(exhausted).lower()} }}"
                    )
            lines.extend([
                f"    let ac0 = array_combinations<u64, Nums, K0>(move {nums_expr(4)})",
                "    assert ac0.indices.len() == 0",
            ])
            for i in range(2):
                row = oracle_rows[f"ac0_{i}"]
                if row[0] == "none":
                    lines.append(f"    assert match combinations__CombinationsGeneric_I__Idx__next__I_std__vec__Vec_usize_<u64, Nums>(mut ac0) {{ .Some(v) => false, .None => true }}")
                else:
                    lines.append(f"    assert match combinations__CombinationsGeneric_I__Idx__next__I_std__vec__Vec_usize_<u64, Nums>(mut ac0) {{ .Some(v) => v.len() == {row[0]}, .None => false }}")
            lines.extend([
                f"    let circular = circular_array_windows<u64, Nums, K2>(move {nums_expr(4)})",
                "    assert circular.inner.is_none()",
                "    assert circular.iter.iter.is_some()",
                f"    let circular_caller = circular_array_windows_2<u64, Nums, K2>(move {nums_expr(4)})",
                "    assert circular_caller.inner.is_none()",
                "    assert circular_caller.iter.iter.is_some()",
                "",
                "    let zero_ring: ArrayWindowsInner<u64, K0> = ArrayWindowsInner<u64, K0> { window: [], window_start: 0 }",
                "    array_impl__ArrayWindowsInner_T__N__add_to_buffer<u64, K0>(mut zero_ring, 9)",
                "    assert zero_ring.window.len() == 0",
                "    assert zero_ring.window_start == 0",
                "    let ring: ArrayWindowsInner<u64, K3> = ArrayWindowsInner<u64, K3> { window: [1, 2, 3], window_start: 1 }",
                "    array_impl__ArrayWindowsInner_T__N__add_to_buffer<u64, K3>(mut ring, 9)",
                "    array_impl__ArrayWindowsInner_T__N__add_to_buffer<u64, K3>(mut ring, 8)",
            ])
            ring = oracle_rows["ring2"]
            lines.extend([
                "    let make_ring: ArrayWindowsInner<u64, K3> = ArrayWindowsInner<u64, K3> { window: [1, 2, 3], window_start: 1 }",
                "    let made = array_impl__ArrayWindowsInner_T__N__make_window<u64, K3>(make_ring)",
                "    assert made.len() == 3",
                f"    assert made[0] == {oracle_rows['made'][0]}",
                f"    assert made[1] == {oracle_rows['made'][1]}",
                f"    assert made[2] == {oracle_rows['made'][2]}",
                "    let text_ring: ArrayWindowsInner<str, K3> = ArrayWindowsInner<str, K3> { window: [\"a\", \"bb\", \"ccc\"], window_start: 2 }",
                "    let text_window = array_impl__ArrayWindowsInner_T__N__make_window<str, K3>(text_ring)",
                f"    assert text_window[0] == \"{oracle_rows['textwindow'][0]}\"",
                f"    assert text_window[1] == \"{oracle_rows['textwindow'][1]}\"",
                f"    assert text_window[2] == \"{oracle_rows['textwindow'][2]}\"",
                f"    let lazy = lazy_buffer__LazyBuffer_I__new<u64, Nums>(move {nums_expr(5)})",
                "    lazy_buffer__LazyBuffer_I__prefill<u64, Nums>(mut lazy, 3)",
                "    let got = lazy_buffer__LazyBuffer_I__get_array<u64, Nums, K3>(lazy, move [2, 0, 1])",
                f"    assert got[0] == {oracle_rows['gotarray'][0]}",
                f"    assert got[1] == {oracle_rows['gotarray'][1]}",
                f"    assert got[2] == {oracle_rows['gotarray'][2]}",
                f"    let lazy_extract = lazy_buffer__LazyBuffer_I__new<u64, Nums>(move {nums_expr(5)})",
                "    lazy_buffer__LazyBuffer_I__prefill<u64, Nums>(mut lazy_extract, 3)",
                "    let extracted = _usize__K__extract_item<u64, K3, Nums>([2, 0, 1], lazy_extract)",
                f"    assert extracted[0] == {oracle_rows['gotarray'][0]}",
                f"    assert extracted[1] == {oracle_rows['gotarray'][1]}",
                f"    assert extracted[2] == {oracle_rows['gotarray'][2]}",
            ])
            lines.extend([
                f"    assert ring.window[0] == {ring[0]}",
                f"    assert ring.window[1] == {ring[1]}",
                f"    assert ring.window[2] == {ring[2]}",
                f"    assert ring.window_start == {ring[3]}",
                "}",
            ])
            def ticks(name, values):
                expected = json.loads(values)
                checks = [f"{name}.len() == {len(expected)}"]
                checks.extend(f"{name}[{i}].value == {v}" for i, v in enumerate(expected))
                return " && ".join(checks)

            for n in [0, 1, 2, 4, 6]:
                for k in [0, 1, 3, 5]:
                    lines.extend([
                        f'test "linear and circular array length {k} input {n}" {{',
                        f"    let linear = array_windows<Tick, Ticks, K{k}>(move Ticks {{ index: 0, end: {n} }})",
                        f"    let it = circular_array_windows<Tick, Ticks, K{k}>(move Ticks {{ index: 0, end: {n} }})",
                    ])
                    for skip in [0, 1]:
                        lines.append(f"    let fold{skip} = array_windows<Tick, Ticks, K{k}>(move Ticks {{ index: 0, end: {n} }})")
                        if skip:
                            lines.append(f"    let prior = array_impl__ArrayWindows_I__N__next<Tick, Ticks, K{k}>(mut fold1)")
                        total, = oracle_rows[f"fold{k}_{n}_{skip}"]
                        lines.append(
                            f"    assert array_impl__ArrayWindows_I__N__fold<Tick, Ticks, K{k}, u64, FoldTicks>("
                            f"move fold{skip}, move 17u64, move FoldTicks {{ step: 0 }}) == {total}"
                        )
                    for step in range(n + 2):
                        window, *state = oracle_rows[f"linear{k}_{n}_{step}"]
                        found = "false" if window == "none" else ticks("v", window)
                        lines.append(
                            f"    assert match array_impl__ArrayWindows_I__N__next<Tick, Ticks, K{k}>(mut linear)"
                            f" {{ .Some(v) => {found}, .None => {str(window == 'none').lower()} }}"
                        )
                        if state:
                            start, ring = state
                            lines.append(
                                f"    assert match linear.inner {{ .Some(s) => s.window_start == {start}"
                                f" && {ticks('s.window', ring)}, .None => false }}"
                            )
                        else:
                            lines.append("    assert linear.inner.is_none()")
                        window, *state = oracle_rows[f"round{k}_{n}_{step}"]
                        found = "false" if window == "none" else ticks("v", window)
                        lines.append(
                            f"    assert match array_impl__CircularArrayWindows_I__N__next<Tick, Ticks, K{k}>(mut it)"
                            f" {{ .Some(v) => {found}, .None => {str(window == 'none').lower()} }}"
                        )
                        if state:
                            pos, start, prefix, ring = state
                            lines.append(
                                f"    assert match it.inner {{ .Some(s) => s.prefix_pos == {pos}"
                                f" && s.arraywin.window_start == {start} && {ticks('s.prefix', prefix)}"
                                f" && {ticks('s.arraywin.window', ring)}, .None => false }}"
                            )
                        else:
                            lines.append("    assert it.inner.is_none()")
                    lines.append("}")
            test = port / "const_iter_arrays_test.blood"
            test.write_text("\n".join(lines) + "\n")
            env = blood_env()
            native = subprocess.run(
                ["blood", "test", "--engine", "native", "--db", root / "native-db", test],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(native.returncode, 0, native.stdout + native.stderr)
            self.assertIn("listed=0 picked=21 executed=21 passed=21 failed=0 skipped=0 refused=0", native.stdout)
            check = subprocess.run(
                ["blood", "check", "--json", "--all-errors", "--db", root / "check-db"],
                cwd=port,
                capture_output=True,
                text=True,
                env=env,
            )
            self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
            self.assertEqual(json.loads(check.stdout)["diagnostics"], [])


if __name__ == "__main__":
    unittest.main()

// Linked to the generated Blood program by test_shared_cell_fields.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn run_cell(token: u64, mode: i32, n: i32) -> i64;
}

struct Probe {
    holder: Holder,
    actions: RefCell<Vec<i32>>,
}

#[unsafe(no_mangle)]
extern "C" fn cell_op(token: u64, kind: i32, value: i32) -> i32 {
    // The synchronous caller keeps this stack probe alive until return.
    let probe = unsafe { &*(token as *const Probe) };
    probe.actions.borrow_mut().push(kind);
    let s = &probe.holder;
    match kind {
        0 => return s.first.x.get(),
        1 => s.second.x.set(value),
        2 => s.count.set(value),
        3 => return s.count.get(),
        4 => s.first.y.set(value),
        5 => return s.first.y.get(),
        _ => unreachable!(),
    }
    0
}

fn exercise(port: bool, alias: bool, mode: i32, n: i32) -> (Option<i64>, [i32; 5]) {
    let state = |v| {
        Rc::new(State {
            x: Cell::new(v),
            y: Cell::new(-5),
        })
    };
    let first = state(i32::MAX);
    let second = if alias { first.clone() } else { state(-4) };
    let probe = Probe {
        holder: Holder {
            first,
            second,
            count: Cell::new(10),
            extra: RefCell::default(),
        },
        actions: RefCell::default(),
    };
    let s = &probe.holder;
    // An unrelated loan must not be observed by the field access.
    let _guard = s.extra.borrow_mut();
    let result = if port {
        let result = unsafe { run_cell(&raw const probe as u64, mode, n) };
        let expected: &[i32] = match n {
            7 => &[0, 1],
            13 => &[0, 1, 0, 2],
            _ => &[0, 1, 0, 2, 3, 4, 5],
        };
        assert_eq!(probe.actions.take(), expected);
        (unsafe { blood_last_trap_code() } == 0).then_some(result)
    } else {
        catch_unwind(AssertUnwindSafe(|| match mode {
            0 | 1 => s.run(n, 4u8),
            2 => call(s, n),
            _ => outer(s, n),
        }))
        .ok()
        .map(|result| match result {
            Ok(v) => i64::from(v),
            Err(e) => i64::from(e) + (1 << 32),
        })
    };
    assert_eq!(Rc::strong_count(&s.first), if alias { 2 } else { 1 });
    (
        result,
        [
            s.first.x.get(),
            s.second.x.get(),
            s.first.y.get(),
            s.second.y.get(),
            s.count.get(),
        ],
    )
}
fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) }
    for mode in 0..4 {
        for alias in [false, true] {
            for n in [0, 7, 13, -9, i32::MIN, i32::MAX] {
                assert_eq!(
                    exercise(false, alias, mode, n),
                    exercise(true, alias, mode, n)
                );
            }
        }
    }
    unsafe { blood_thread_leave() }
}

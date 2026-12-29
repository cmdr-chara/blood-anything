// Appended to the source of test_one_shot_thread_adapters.
use std::cell::{Ref, RefMut};
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn adapt(mode: i32, n: i32) -> i32;
}

enum Loan {
    Exclusive(RefMut<'static, Model>),
    Shared(Ref<'static, Model>),
    Local,
}

thread_local! {
    static ACTIVE: RefCell<Option<Loan>> = const { RefCell::new(None) };
    static EVENTS: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
}

fn enter(action: i32) -> Option<Loan> {
    if action == 6 {
        return OTHER.with(|_| Some(Loan::Local));
    }
    STATE.with(|s| {
        // SAFETY: ACTIVE is private to this thread. Its guard is removed
        // before adapt returns (checked even on traps) and TLS teardown.
        let cell: &'static RefCell<Model> = unsafe { &*std::ptr::from_ref(s) };
        match action {
            5 => cell.try_borrow().ok().map(Loan::Shared),
            _ => cell.try_borrow_mut().ok().map(Loan::Exclusive),
        }
    })
}

#[unsafe(no_mangle)]
extern "C" fn access_op(action: i32, id: u64, delta: i32) -> i64 {
    EVENTS.with_borrow_mut(|events| events.push(action));
    if action == 0 {
        let Some(loan) = enter(delta) else { return 0 };
        assert!(ACTIVE.replace(Some(loan)).is_none());
        return 50 + i64::from(delta);
    }
    if action == 7 {
        assert_eq!(id, 50 + delta as u64);
        drop(ACTIVE.take().unwrap());
        return 1;
    }
    assert_eq!(id, 50 + action as u64);
    ACTIVE.with_borrow_mut(|guard| {
        let result = catch_unwind(AssertUnwindSafe(|| match guard.as_mut().unwrap() {
            Loan::Local => OTHER.with(|p| p.scale(delta)),
            Loan::Shared(s) => {
                assert!(STATE.with(|c| c.try_borrow_mut().is_err()));
                s.point.scale(delta)
            }
            Loan::Exclusive(s) => {
                assert!(STATE.with(|c| c.try_borrow().is_err()));
                match action {
                    1 => s.point.shift(delta),
                    2 => s.point.x,
                    3 => {
                        s.point.x = delta;
                        0
                    }
                    4 => {
                        s.point.clear();
                        0
                    }
                    _ => unreachable!(),
                }
            }
        }));
        result.map_or(1 << 32, i64::from)
    })
}

fn invoke(port: bool, mode: i32, n: i32, conflict: bool) -> Option<i32> {
    if !port {
        return catch_unwind(|| match mode {
            0 => shift_by(n),
            1 => direct(n),
            2 => through(n),
            3 | 4 => tagged(n, 255u8),
            5 => outer(n),
            6 => checked(n).unwrap_or_else(i32::from),
            7 => read(),
            8 => {
                write(n);
                0
            }
            9 => exclusive(),
            10 => {
                custom();
                0
            }
            11 => shared(n),
            _ => simple(n),
        })
        .ok();
    }
    // SAFETY: the thread is entered, with matching scalar ABI.
    let (value, trap) = unsafe { (adapt(mode, n), blood_last_trap_code()) };
    assert!(ACTIVE.take().is_none());
    let events = EVENTS.take();
    if mode == 6 && n == 0 {
        assert!(events.is_empty());
    } else if conflict {
        assert_eq!(events, [0]);
    } else {
        let action = match mode {
            7 | 9 => 2,
            8 => 3,
            10 => 4,
            11 => 5,
            12 => 6,
            _ => 1,
        };
        assert_eq!(events, [0, action, 7]);
    }
    (trap == 0).then_some(value)
}

fn run(port: bool) -> Vec<(Option<i32>, i32, Vec<u8>)> {
    if port {
        // SAFETY: each run has a fresh thread, with matching leave below.
        unsafe { assert_eq!(blood_thread_enter(), 0) };
    }
    assert_eq!(invoke(port, 6, 0, false), Some(42));
    assert_eq!(invoke(port, 12, 5, false), Some(40));
    assert_eq!(INITIALIZATIONS.get(), 0);
    let mut trace = vec![];
    for mode in 0..=12 {
        let mut record = |result| {
            STATE.with_borrow(|s| {
                trace.push((result, s.point.x, s.point.bytes.clone()));
            })
        };
        record(invoke(port, mode, 12, false));
        record(STATE.with_borrow(|_| invoke(port, mode, 9, mode < 11)));
        record(STATE.with_borrow_mut(|_| invoke(port, mode, 7, mode < 12)));
        record(invoke(port, mode, -3, false));
        record(invoke(port, mode, 1, false));
    }
    assert_eq!(INITIALIZATIONS.get(), 1);
    if port {
        unsafe { blood_thread_leave() };
    }
    trace
}

fn main() {
    let rust = std::thread::spawn(|| run(false)).join().unwrap();
    let blood = std::thread::spawn(|| run(true)).join().unwrap();
    assert_eq!(rust, blood);
}

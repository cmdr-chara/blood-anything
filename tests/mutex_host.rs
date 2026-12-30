// Appended to the Rust fixture in test_mutex_statements.
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn send_locked(mode: i32, i: i32, x: i32, first: bool, last: bool) -> i32;
}

thread_local! {
    static MIXER: RefCell<Option<Mixer>> = const { RefCell::new(None) };
}

#[unsafe(no_mangle)]
extern "C" fn emit_locked(
    token: u64,
    side: i32,
    x: i32,
    a: i32,
    b: i32,
    c: i32,
    fail: bool,
) -> bool {
    catch_unwind(|| {
        assert_eq!(token, 73);
        MIXER.with_borrow(|slot| {
            let owner = slot.as_ref().unwrap();
            let field = if side == 0 { &owner.left } else { &owner.right };
            field.lock().unwrap().put(x, [a, b], (c, fail));
        });
    })
    .is_ok()
}

#[derive(Debug, PartialEq)]
struct Observation {
    ok: bool,
    poisoned: [bool; 2],
    values: [Vec<i32>; 2],
}

fn run(port: bool, mode: i32, alias: bool, poison: i32) -> Vec<Observation> {
    let create = || Arc::new(Mutex::new(Recorder(vec![])));
    let left = create();
    let right = if alias { left.clone() } else { create() };
    let mixer = Mixer {
        left: left.clone(),
        right: right.clone(),
    };
    MIXER.replace(Some(mixer));
    if poison != 0 {
        let peer = if poison == 1 {
            left.clone()
        } else {
            right.clone()
        };
        let thread = std::thread::spawn(move || {
            let mut guard = peer.lock().unwrap();
            guard.0.push(-1);
            panic!("peer failed");
        });
        assert!(thread.join().is_err());
    }
    let mut trace = Vec::new();
    for (i, x, first, last) in [
        (0, 3, true, true),
        (-1, 3, false, false),
        (2, 10, false, false),
        (1, -8, false, false),
        (3, 12, false, true),
        (4, 13, false, false),
        (5, 14, true, false),
        (0, 10, false, false),
        (6, 15, false, false),
    ] {
        let ok = if port {
            // SAFETY: entered thread, scalar ABI, holder in MIXER for the call.
            unsafe {
                let result = send_locked(mode, i, x, first, last);
                blood_last_trap_code() == 0 && result == 1
            }
        } else {
            catch_unwind(AssertUnwindSafe(|| {
                MIXER.with_borrow_mut(|slot| {
                    let mixer = slot.as_mut().unwrap();
                    match mode {
                        0 => mixer.send(i, x, first, last),
                        1 => middle(mixer, i, x, first, last),
                        _ => outer(mixer, i, x, first, last),
                    }
                })
            }))
            .is_ok()
        };
        let values = [&left, &right].map(|field| match field.try_lock() {
            Ok(guard) => guard.0.clone(),
            Err(std::sync::TryLockError::Poisoned(err)) => err.into_inner().0.clone(),
            Err(_) => panic!("guard still active"),
        });
        trace.push(Observation {
            ok,
            poisoned: [left.is_poisoned(), right.is_poisoned()],
            values,
        });
    }
    MIXER.take();
    assert_eq!(Arc::strong_count(&left), if alias { 2 } else { 1 });
    trace
}

fn main() {
    // SAFETY: one matched enter/leave around the current thread's ABI calls.
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..3 {
        for alias in [false, true] {
            for poison in 0..3 {
                assert_eq!(
                    run(false, mode, alias, poison),
                    run(true, mode, alias, poison)
                );
            }
        }
    }
    unsafe { blood_thread_leave() };
}

// Appended to the source of test_mutex_callbacks.
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn call_locked(mode: i32, id: u64, x: i32, a: i32, b: i32) -> bool;
}

thread_local! {
    static CLIENT: RefCell<Option<Client>> = const { RefCell::new(None) };
}

#[unsafe(no_mangle)]
extern "C" fn store_locked(token: u64, right: bool, id: u64, x: i32, a: i32, b: i32) -> bool {
    catch_unwind(|| {
        assert_eq!(token, 41);
        CLIENT.with_borrow_mut(|c| {
            let mut bank = c.as_mut().unwrap().0.lock().unwrap();
            if right {
                bank.right.push(x, id, [a, b]);
            } else {
                bank.left.save(id, x);
            }
        });
    })
    .is_ok()
}

#[derive(Debug, PartialEq)]
struct Trace {
    ok: bool,
    poisoned: bool,
    left: Vec<(u64, i32)>,
    right: Vec<(u64, i32)>,
}

fn run(port: bool, mode: i32, id: u64, x: i32, a: i32) -> Vec<Trace> {
    let bank = Arc::new_cyclic(|owner: &Weak<Mutex<Bank>>| {
        let create = || Store {
            owner: owner.clone(),
            values: Vec::new(),
        };
        Mutex::new(Bank {
            left: create(),
            right: create(),
        })
    });
    CLIENT.replace(Some(Client(bank.clone())));
    let mut trace = vec![];
    for (id, x, a) in [(id, x, a), (0, 13, 17), (11, 31, 37)] {
        let ok = if port {
            // SAFETY: entered thread and scalar arguments, CLIENT installed.
            unsafe {
                let result = call_locked(mode, id, x, a, 23);
                blood_last_trap_code() == 0 && result
            }
        } else {
            catch_unwind(AssertUnwindSafe(|| {
                CLIENT.with_borrow_mut(|c| {
                    let client = c.as_mut().unwrap();
                    match mode {
                        0 => client.store(id, x),
                        1 => client.append(id, x, [a, 23]),
                        _ => client.both(id, x, [a, 23]),
                    }
                });
            }))
            .is_ok()
        };
        let guard = match bank.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(_) => panic!("guard escaped"),
        };
        trace.push(Trace {
            ok,
            poisoned: bank.is_poisoned(),
            left: guard.left.values.clone(),
            right: guard.right.values.clone(),
        });
    }
    CLIENT.take();
    assert_eq!(Arc::strong_count(&bank), 1);
    trace
}

fn main() {
    // SAFETY: all calls run on this thread, between enter and leave.
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..3 {
        for id in [0, 1, 6, 7, 8, u64::MAX] {
            for (x, a) in [(17, 19), (-1, 21), (13, -1), (-2, 25)] {
                assert_eq!(run(false, mode, id, x, a), run(true, mode, id, x, a));
            }
        }
    }
    unsafe { blood_thread_leave() };
}

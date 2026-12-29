// Appended to the transfer_guard fixture.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn transfer(token: u64, mode: i32) -> i32;
}

enum Guard<'a> {
    Shared(Ref<'a, Vec<u8>>),
    Exclusive(RefMut<'a, Vec<u8>>),
}

struct Probe<'a> {
    store: &'a Store,
    guard: Option<Guard<'a>>,
    acquired: usize,
    released: usize,
}

fn use_guard(store: &Store, guard: Guard<'_>) {
    match guard {
        Guard::Shared(view) => {
            assert!(store.a.try_borrow_mut().is_err());
            assert!(std::ptr::eq(&*view, &*store.a.borrow()));
            assert_eq!(view[0], 255);
        }
        Guard::Exclusive(mut view) => {
            assert!(store.b.try_borrow().is_err());
            assert!(store.b.try_borrow_mut().is_err());
            view.push(128);
        }
    }
}

// The probe lives on the calling stack throughout the synchronous ABI
// call. Its guards borrow the original Store, which outlives the probe.
#[unsafe(no_mangle)]
extern "C" fn acquire_guard(token: u64, op: i32) -> u64 {
    let probe = unsafe { &mut *(token as *mut Probe) };
    assert!(probe.guard.is_none());
    probe.acquired += 1;
    probe.guard = match op {
        0 | 2 => probe.store.a.try_borrow().ok().map(Guard::Shared),
        1 | 3 => probe.store.b.try_borrow_mut().ok().map(Guard::Exclusive),
        _ => unreachable!(),
    };
    if probe.guard.is_some() { token } else { 0 }
}

#[unsafe(no_mangle)]
extern "C" fn finish_guard(ticket: u64) {
    let probe = unsafe { &mut *(ticket as *mut Probe) };
    probe.released += 1;
    use_guard(probe.store, probe.guard.take().unwrap());
}

fn run(store: &Store, mode: i32, blood: bool) -> Option<i32> {
    if blood {
        let available = store.b.try_borrow_mut().is_ok();
        let mut probe = Probe {
            store,
            guard: None,
            acquired: 0,
            released: 0,
        };
        let status = unsafe { transfer(&raw mut probe as u64, mode) };
        let result = (unsafe { blood_last_trap_code() } == 0).then_some(status);
        if mode == 8 {
            // The caller traps with its ticket still live. On return from
            // this frame the probe drops the guard before the next access.
            assert_eq!(matches!(probe.guard, Some(Guard::Exclusive(_))), available);
            if available {
                assert!(store.b.try_borrow().is_err());
            }
        } else {
            assert!(probe.guard.is_none());
        }
        assert_eq!(probe.acquired, 1);
        assert_eq!(probe.released, usize::from(result == Some(1)));
        result
    } else {
        catch_unwind(AssertUnwindSafe(|| {
            let guard = match mode {
                0 | 1 => Some(Guard::Shared(loan(store, 1u8))),
                2 => Some(Guard::Shared(inner(store))),
                3 => Some(Guard::Shared(outer(store))),
                4 => Some(Guard::Exclusive(write(store))),
                5 => read(store).ok().map(Guard::Shared),
                6 => edit(store).ok().map(Guard::Exclusive),
                7 => again(store).ok().map(Guard::Exclusive),
                _ => {
                    let _live = write(store);
                    panic!("caller fault");
                }
            };
            if let Some(g) = guard {
                use_guard(store, g);
                1
            } else {
                0
            }
        }))
        .ok()
    }
}

fn exercise(blood: bool, alias: bool) -> Vec<(Option<i32>, Vec<u8>, Vec<u8>)> {
    let a = Rc::new(RefCell::new(vec![255, 0]));
    let b = if alias {
        a.clone()
    } else {
        Rc::new(RefCell::new(vec![1]))
    };
    let store = Store { a, b };
    let mut log = Vec::new();
    for mode in 0..9 {
        for held in 0..5 {
            let lock = match held {
                0 => Some(Guard::Shared(store.a.borrow())),
                1 => Some(Guard::Exclusive(store.a.borrow_mut())),
                2 => Some(Guard::Shared(store.b.borrow())),
                3 => Some(Guard::Exclusive(store.b.borrow_mut())),
                _ => None,
            };
            let outcome = run(&store, mode, blood);
            drop(lock);
            let left = store.a.borrow_mut().clone();
            let right = store.b.borrow_mut().clone();
            log.push((outcome, left, right));
        }
    }
    log
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for alias in [false, true] {
        assert_eq!(exercise(false, alias), exercise(true, alias));
    }
    unsafe { blood_thread_leave() };
}

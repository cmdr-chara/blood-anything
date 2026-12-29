// Appended to the TLS Clone fixture.
use std::panic::{AssertUnwindSafe, catch_unwind};
#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn clone_read(mode: i32, fail: i32) -> i32;
}

thread_local! {
    static TICKET: RefCell<Option<Payload>> = const { RefCell::new(None) };
}

#[unsafe(no_mangle)]
extern "C" fn acquire_clone(op: i32) -> u64 {
    let result = catch_unwind(|| match op {
        0 => RAW.with(|r| Some(r.borrow().clone())),
        1 => MAYBE.with(|r| r.borrow().clone()),
        _ => unreachable!(),
    });
    match result {
        Ok(Some(value)) => {
            let id = value.data.as_ptr() as u64;
            assert!(TICKET.replace(Some(value)).is_none());
            id
        }
        Ok(None) => 0,
        Err(_) => 1,
    }
}

fn check_owner(value: &Payload) {
    let check = |source: &Payload| {
        assert!(Rc::ptr_eq(&value.shared, &source.shared));
        assert_eq!(Rc::strong_count(&source.shared), 2);
        assert_ne!(source.data.as_ptr(), value.data.as_ptr());
        assert_eq!(value.data, [source.data.as_slice(), &[255]].concat());
    };
    if value.data[0] == 0 {
        RAW.with_borrow(check);
    } else {
        MAYBE.with_borrow(|s| check(s.as_ref().unwrap()));
    }
}

#[unsafe(no_mangle)]
extern "C" fn release_clone(token: u64) -> bool {
    let owner = TICKET.take().unwrap();
    assert_eq!(token, owner.data.as_ptr() as u64);
    check_owner(&owner);
    catch_unwind(AssertUnwindSafe(|| drop(owner))).is_ok()
}

#[derive(Debug, PartialEq)]
struct Outcome {
    result: Option<i32>,
    events: Vec<(u8, bool, bool)>,
    counts: (i32, i32),
}

fn run(port: bool, mode: i32, scenario: i32, fail: bool) -> Outcome {
    let raw = RAW.with_borrow(|r| {
        r.shared.set(0);
        Rc::downgrade(&r.shared)
    });
    MAYBE.set((scenario != 3).then(|| Payload {
        data: vec![9, 0, 17],
        shared: Rc::new(Cell::new(0)),
        copy: false,
    }));
    FAIL.set(scenario);
    let result = RAW.with(|r| {
        MAYBE.with(|m| {
            let _raw = (scenario == 4).then(|| r.borrow_mut());
            let _maybe = (scenario == 5).then(|| m.borrow_mut());
            let _shared = (scenario == 6).then(|| r.borrow());
            if port {
                let status = unsafe { clone_read(mode, fail.into()) };
                let ok = unsafe { blood_last_trap_code() == 0 };
                if let Some(owner) = TICKET.take() {
                    assert!(!ok && fail);
                    check_owner(&owner);
                }
                ok.then_some(status)
            } else {
                catch_unwind(AssertUnwindSafe(|| {
                    let owner = match mode {
                        0 | 1 => direct(1u8),
                        2 => first(),
                        3 => second(),
                        4 => match optional() {
                            None => return 0,
                            Some(v) => v,
                        },
                        _ => unreachable!(),
                    };
                    check_owner(&owner);
                    assert!(!fail);
                    1
                }))
                .ok()
            }
        })
    });
    assert_eq!(raw.strong_count(), 1);
    let counts = (
        RAW.with_borrow_mut(|r| r.shared.get()),
        MAYBE.with_borrow_mut(|m| m.as_ref().map_or(0, |r| r.shared.get())),
    );
    Outcome {
        result,
        events: EVENTS.take(),
        counts,
    }
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..5 {
        for scenario in 0..7 {
            for fail in [true, false] {
                // Rust aborts on a second panic during unwinding.
                if scenario == 2 && fail {
                    continue;
                }
                let expected = run(false, mode, scenario, fail);
                assert_eq!(
                    expected,
                    run(true, mode, scenario, fail),
                    "{mode}/{scenario}/{fail}"
                );
            }
        }
    }
    unsafe { blood_thread_leave() };
}

// Appended to the Rust input from test_move_thread_local_rc.
use std::panic::{AssertUnwindSafe, catch_unwind};

thread_local! {
    static PENDING: RefCell<Option<(u64, Handle)>> = const { RefCell::new(None) };
    static NEXT_CALLBACK: RefCell<Option<Callback>> = const { RefCell::new(None) };
    static DROPS: RefCell<Vec<(Vec<u8>, bool)>> = const { RefCell::new(Vec::new()) };
    static RETAINED: RefCell<Option<Handle>> = const { RefCell::new(None) };
    static READS: RefCell<Vec<(i32, i32)>> = const { RefCell::new(Vec::new()) };
}

impl Drop for Payload {
    fn drop(&mut self) {
        let held = SLOT.with(|slot| slot.try_borrow_mut().is_err());
        DROPS.with_borrow_mut(|log| log.push((self.0.clone(), held)));
        if self.0.get(1) == Some(&77) {
            panic!("old owner dropped");
        }
    }
}

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn transfer(id: u64, mode: i32, tag: u8) -> i32;
    fn fetch(mode: i32) -> u64;
}

#[unsafe(no_mangle)]
extern "C" fn read_op(key: i32, op: i32) -> i32 {
    READS.with_borrow_mut(|log| log.push((key, op)));
    match (key, op) {
        (0, 0) => SLOT.with(|s| s.try_borrow().map_or(-1, |v| i32::from(v.is_some()))),
        (1, 0) => RAW.with(|s| s.try_borrow().map_or(-1, |_| 1)),
        // Only the Default call can re-enter Rust between these steps.
        // Invoke it with the real exclusive loan and stop panic at the ABI.
        (2, 0) => SLOT.with(|s| s.try_borrow_mut().map_or(-1, |v| i32::from(v.is_some()))),
        (2, 3) => i32::from(
            catch_unwind(|| {
                SLOT.with_borrow_mut(|slot| {
                    assert!(slot.is_none());
                    *slot = Some(Handle::default());
                })
            })
            .is_ok(),
        ),
        (0 | 2, 1) => {
            RETAINED.set(SLOT.with_borrow(Clone::clone));
            1
        }
        (1, 1) => {
            RETAINED.set(Some(RAW.with_borrow(Clone::clone)));
            1
        }
        (_, 2) => 1,
        _ => -1,
    }
}

fn initialize(port: bool, mode: i32, expected_ops: &[i32]) -> Result<Handle, ()> {
    if !port {
        return catch_unwind(|| match mode {
            6 => canonical(),
            7 | 8 => lazy_tagged(42u8),
            9 => lazy_outer(42),
            _ => lazy(),
        })
        .map_err(|_| ());
    }
    // SAFETY: scalar ABI with the runtime entered on this thread.
    let (ticket, trap) = unsafe {
        let ticket = fetch(mode);
        (ticket, blood_last_trap_code())
    };
    assert_eq!(
        READS.take(),
        expected_ops.iter().map(|op| (2, *op)).collect::<Vec<_>>()
    );
    let value = RETAINED.take();
    if trap != 0 {
        assert!(value.is_none());
        return Err(());
    }
    assert_eq!(ticket, 331);
    Ok(value.unwrap())
}

fn exercise_default(port: bool) {
    COUNT.set(0);
    for mode in 5..=9 {
        let previous = COUNT.get();
        FAIL.set(true);
        SLOT.with_borrow(|_| assert!(initialize(port, mode, &[0]).is_err()));
        SLOT.with_borrow_mut(|_| assert!(initialize(port, mode, &[0]).is_err()));
        assert_eq!(COUNT.get(), previous);
        assert!(initialize(port, mode, &[0, 3, 2]).is_err());
        assert!(SLOT.with_borrow(Option::is_none));
        assert_eq!(COUNT.get(), previous + 1);
        FAIL.set(false);
        let fresh = initialize(port, mode, &[0, 3, 1, 2]).unwrap();
        assert_eq!(fresh.borrow().0, [255, 0, previous + 2]);
        assert_eq!(Rc::strong_count(&fresh), 2);
        fresh.borrow_mut().0.push(42);
        FAIL.set(true);
        let hit = initialize(port, mode, &[0, 1, 2]).unwrap();
        assert_eq!(COUNT.get(), previous + 2);
        assert!(Rc::ptr_eq(&hit, &fresh));
        assert_eq!(Rc::strong_count(&fresh), 3);
        assert!(Rc::ptr_eq(&SLOT.take().unwrap(), &hit));
        assert_eq!(hit.borrow().0, [255, 0, previous + 2, 42]);
    }
    FAIL.set(false);
}

fn load(port: bool, mode: i32) -> Result<Option<Handle>, ()> {
    if !port {
        return catch_unwind(|| match mode {
            1 | 2 => get_tagged(255u8),
            3 => outer(2),
            4 => Some(current()),
            _ => read(),
        })
        .map_err(|_| ());
    }
    // The pure getter is the entire FFI call. Keep the real shared guard
    // scoped to that call and check each reborrow, retain and release event.
    let run = || unsafe {
        let ticket = fetch(mode);
        (ticket, blood_last_trap_code())
    };
    let (ticket, trap) = if mode == 4 {
        RAW.with(|s| {
            let _guard = s.try_borrow();
            run()
        })
    } else {
        SLOT.with(|s| {
            let _guard = s.try_borrow();
            run()
        })
    };
    let log = READS.take();
    let value = RETAINED.take();
    let key = i32::from(mode == 4);
    if trap != 0 {
        assert_eq!(log, [(key, 0)]);
        assert!(value.is_none());
        return Err(());
    }
    if value.is_some() {
        assert_eq!(ticket, 329 + key as u64);
        assert_eq!(log, [(key, 0), (key, 1), (key, 2)]);
    } else {
        assert_eq!(ticket, 0);
        assert_eq!(log, [(key, 0), (key, 2)]);
    }
    Ok(value)
}

#[unsafe(no_mangle)]
extern "C" fn put(key: i32, id: u64) -> i32 {
    // Consume exactly once before accessing the key, including on conflict.
    // Rust unwinding stops at the ABI and the Blood layer traps on failure.
    let result = catch_unwind(|| {
        if key == 2 {
            assert_eq!(id, 712);
            CALLBACK.with(|slot| *slot.borrow_mut() = Some(NEXT_CALLBACK.take().unwrap()));
            return;
        }
        let value = PENDING.take().map(|(expected, value)| {
            assert_eq!(id, expected);
            value
        });
        assert_eq!(id == 0, value.is_none());
        match key {
            0 => SLOT.with(|cell| *cell.borrow_mut() = value),
            1 => RAW.with(|cell| *cell.borrow_mut() = value.unwrap()),
            _ => unreachable!(),
        }
    });
    i32::from(result.is_ok())
}

fn invoke(port: bool, mode: i32, tag: u8, value: Option<Handle>) -> Result<i32, ()> {
    if port {
        let id = value.as_ref().map_or(0, |_| 500 + u64::from(tag));
        assert!(PENDING.replace(value.map(|v| (id, v))).is_none());
        // SAFETY: scalar ABI only, with runtime entered on this thread.
        let (ret, trap) = unsafe {
            let ret = transfer(id, mode, tag);
            (ret, blood_last_trap_code())
        };
        assert!(PENDING.take().is_none());
        return if trap == 0 { Ok(ret) } else { Err(()) };
    }
    catch_unwind(AssertUnwindSafe(|| {
        match mode {
            0 | 1 => set(value),
            2 => raw(value.unwrap()),
            3 | 4 => return tagged::<u8>(value.unwrap(), tag).into(),
            5 => return relay(value.unwrap(), tag).into(),
            6 => return checked(value.unwrap(), tag).unwrap_or(253).into(),
            _ => install(value.unwrap()),
        }
        1
    }))
    .map_err(|_| ())
}

fn handle(tag: u8) -> Handle {
    Rc::new(RefCell::new(Payload(vec![0, tag, 255])))
}

#[derive(Debug, PartialEq)]
struct Trace {
    results: Vec<Result<i32, ()>>,
    drops: Vec<(Vec<u8>, bool)>,
}

fn exercise(port: bool) -> Trace {
    let mut results = Vec::new();
    for mode in 0..=3 {
        assert!(load(port, mode).unwrap().is_none());
    }
    let mask = 0xa5;
    let callback: Callback = Rc::new(move |v| v ^ mask);
    if port {
        NEXT_CALLBACK.set(Some(callback.clone()));
        // SAFETY: scalar ticket for NEXT_CALLBACK on this thread.
        unsafe {
            assert_eq!(transfer(712, 8, 0), 1);
            assert_eq!(blood_last_trap_code(), 0);
        }
    } else {
        register(callback.clone());
    }
    let installed = CALLBACK.take().unwrap();
    assert!(Rc::ptr_eq(&callback, &installed));
    results.push(Ok(installed(255).into()));
    for (mode, tag) in [
        (7, 1),
        (1, 255),
        (3, 42),
        (4, 129),
        (5, 37),
        (6, 0),
        (6, 17),
    ] {
        let alias = handle(tag);
        results.push(invoke(port, mode, tag, Some(alias.clone())));
        assert_eq!(Rc::strong_count(&alias), 2);
        alias.borrow_mut().0.push(19);
        SLOT.with_borrow(|slot| {
            for entry in 0..=3 {
                let _exclusive = alias.borrow_mut();
                let cloned = load(port, entry).unwrap().unwrap();
                assert!(Rc::ptr_eq(&cloned, &alias));
                assert_eq!(Rc::strong_count(&alias), 3);
            }
            assert_eq!(Rc::strong_count(&alias), 2);
            let actual = slot.as_ref().unwrap();
            assert!(Rc::ptr_eq(actual, &alias));
            assert_eq!(actual.borrow().0, [0, tag, 255, 19]);
        });
    }
    SLOT.with(|slot| {
        let held = slot.borrow();
        results.push(invoke(port, 5, 88, Some(handle(88))));
        assert_eq!(held.as_ref().unwrap().borrow().0[1], 17);
        drop(held);
        let held = slot.borrow_mut();
        for mode in 0..=3 {
            assert!(load(port, mode).is_err());
        }
        results.push(invoke(port, 1, 99, Some(handle(99))));
        assert_eq!(held.as_ref().unwrap().borrow().0[1], 17);
    });
    results.push(invoke(port, 7, 77, Some(handle(77))));
    results.push(invoke(port, 7, 78, Some(handle(78))));
    SLOT.with_borrow(|slot| assert_eq!(slot.as_ref().unwrap().borrow().0[1], 78));
    let retained = load(port, 3).unwrap().unwrap();
    results.push(invoke(port, 0, 0, None));
    assert_eq!(Rc::strong_count(&retained), 1);
    assert_eq!(retained.borrow().0, [0, 78, 255]);
    drop(retained);
    assert!(SLOT.with_borrow(Option::is_none));
    let alias = handle(56);
    results.push(invoke(port, 2, 56, Some(alias.clone())));
    RAW.with_borrow(|actual| assert!(Rc::ptr_eq(actual, &alias)));
    assert!(Rc::ptr_eq(&load(port, 4).unwrap().unwrap(), &alias));
    RAW.with_borrow_mut(|_| assert!(load(port, 4).is_err()));
    RAW.set(Rc::new(RefCell::new(Payload(vec![]))));
    assert_eq!(Rc::strong_count(&alias), 1);
    drop(alias);
    exercise_default(port);
    Trace {
        results,
        drops: DROPS.take(),
    }
}

fn main() {
    let expected = exercise(false);
    assert_eq!(expected.results.iter().filter(|r| r.is_err()).count(), 3);
    assert!(
        expected
            .drops
            .iter()
            .any(|(v, held)| v == &[0, 1, 255, 19] && *held)
    );
    // SAFETY: the runtime is entered and left exactly once on this thread.
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    let actual = exercise(true);
    unsafe { blood_thread_leave() };
    assert_eq!(actual, expected);
}

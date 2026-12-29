// Appended to the Rust input from test_move_thread_local_rc.
use std::panic::{AssertUnwindSafe, catch_unwind};

thread_local! {
    static PENDING: RefCell<Option<(u64, Handle)>> = const { RefCell::new(None) };
    static NEXT_CALLBACK: RefCell<Option<Callback>> = const { RefCell::new(None) };
    static DROPS: RefCell<Vec<(Vec<u8>, bool)>> = const { RefCell::new(Vec::new()) };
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
        results.push(invoke(port, 1, 99, Some(handle(99))));
        assert_eq!(held.as_ref().unwrap().borrow().0[1], 17);
    });
    results.push(invoke(port, 7, 77, Some(handle(77))));
    results.push(invoke(port, 7, 78, Some(handle(78))));
    SLOT.with_borrow(|slot| assert_eq!(slot.as_ref().unwrap().borrow().0[1], 78));
    results.push(invoke(port, 0, 0, None));
    assert!(SLOT.with_borrow(Option::is_none));
    let alias = handle(56);
    results.push(invoke(port, 2, 56, Some(alias.clone())));
    RAW.with_borrow(|actual| assert!(Rc::ptr_eq(actual, &alias)));
    RAW.set(Rc::new(RefCell::new(Payload(vec![]))));
    assert_eq!(Rc::strong_count(&alias), 1);
    drop(alias);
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

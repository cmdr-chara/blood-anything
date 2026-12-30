// Appended to the source in test_temporary_rc_field.
use std::panic::catch_unwind;

thread_local! {
    static TEMP: RefCell<Option<Handle>> = const { RefCell::new(None) };
    static OPS: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
    static DROPS: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
}

impl Drop for State {
    fn drop(&mut self) {
        DROPS.with_borrow_mut(|v| v.push(self.bytes.clone()));
    }
}

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn project(mode: i32) -> i32;
}

#[unsafe(no_mangle)]
extern "C" fn op(mode: i32, ticket: u64) -> i64 {
    OPS.with_borrow_mut(|v| v.push(mode));
    match mode {
        0 => SLOT.with(|s| s.try_borrow_mut().map_or(-1, |v| i64::from(v.is_some()))),
        // The only re-entrant operation is the initializer. It must
        // observe the slot as exclusively borrowed throughout.
        1 | 2 => i64::from(
            catch_unwind(|| {
                SLOT.with_borrow_mut(|s| {
                    assert!(s.is_none());
                    let state = if mode == 1 {
                        State::seeded()
                    } else {
                        State::default()
                    };
                    *s = Some(Rc::new(RefCell::new(state)));
                })
            })
            .is_ok(),
        ),
        3 => {
            assert!(TEMP.replace(SLOT.with_borrow(Clone::clone)).is_none());
            953
        }
        4 => 0,
        5 | 6 => {
            assert_eq!(ticket, 953);
            let temp = TEMP.take().unwrap();
            SLOT.with_borrow_mut(|s| assert!(Rc::ptr_eq(s.as_ref().unwrap(), &temp)));
            temp.try_borrow().map_or(1 << 32, |state| {
                if mode == 5 {
                    i64::from(state.age)
                } else {
                    i64::from(state.debug)
                }
            })
        }
        _ => unreachable!(),
    }
}

fn invoke(port: bool, mode: i32, expected: &[i32]) -> Result<i32, ()> {
    if !port {
        return catch_unwind(|| match mode {
            0 => years(),
            1 => other(),
            2 => i32::from(flag()),
            3 => numeric() as i32,
            4 | 5 => tagged(255u8),
            6 => outer(255),
            7 => checked(0).unwrap_err().into(),
            _ => checked(1).unwrap(),
        })
        .map_err(|_| ());
    }
    // SAFETY: scalar ABI, entered on this thread.
    let (value, trap) = unsafe {
        let value = project(mode);
        (value, blood_last_trap_code())
    };
    assert_eq!(OPS.take(), expected);
    assert!(TEMP.take().is_none());
    (trap == 0).then_some(value).ok_or(())
}

fn exercise(port: bool) {
    for mode in 0..=8 {
        COUNT.set(0);
        FAIL.set(true);
        if mode == 7 {
            SLOT.with_borrow_mut(|_| assert_eq!(invoke(port, mode, &[]), Ok(55)));
            assert_eq!(COUNT.get(), 0);
            continue;
        }
        SLOT.with_borrow(|_| assert_eq!(invoke(port, mode, &[0]), Err(())));
        SLOT.with_borrow_mut(|_| assert_eq!(invoke(port, mode, &[0]), Err(())));
        assert_eq!(COUNT.get(), 0);
        let read = if mode == 2 { 6 } else { 5 };
        let init = if mode == 1 { 2 } else { 1 };
        if mode != 1 {
            assert_eq!(invoke(port, mode, &[0, 1, 4]), Err(()));
            assert_eq!(COUNT.get(), 1);
            assert!(SLOT.with_borrow(Option::is_none));
        }
        FAIL.set(false);
        let fresh = invoke(port, mode, &[0, init, 3, 4, read]).unwrap();
        assert_eq!(fresh, if matches!(mode, 1 | 2) { 0 } else { -742 });
        let alias = SLOT.with_borrow(Clone::clone).unwrap();
        assert_eq!(Rc::strong_count(&alias), 2);
        let mut held = alias.borrow_mut();
        if mode == 1 {
            assert!(held.bytes.is_empty());
        } else {
            assert_eq!(held.bytes, [0, 255, 2]);
        }
        held.age = -123;
        held.debug = false;
        held.bytes.push(99);
        let bytes = held.bytes.clone();
        FAIL.set(true);
        assert_eq!(invoke(port, mode, &[0, 3, 4, read]), Err(()));
        assert_eq!(Rc::strong_count(&alias), 2);
        drop(held);
        let shared = alias.borrow();
        let hit = invoke(port, mode, &[0, 3, 4, read]).unwrap();
        assert_eq!(hit, if mode == 2 { 1 } else { -123 });
        assert_eq!(COUNT.get(), if mode == 1 { 0 } else { 2 });
        drop(shared);
        assert!(Rc::ptr_eq(&alias, &SLOT.take().unwrap()));
        assert_eq!(Rc::strong_count(&alias), 1);
        assert!(DROPS.take().is_empty());
        drop(alias);
        assert_eq!(DROPS.take(), [bytes]);
    }
}

fn main() {
    exercise(false);
    // SAFETY: matching entry and exit on this thread.
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    exercise(true);
    unsafe { blood_thread_leave() };
}

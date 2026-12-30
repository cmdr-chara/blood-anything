// Appended to the source in test_exclusive_rc_dispatch.
use std::cell::{Cell, RefMut};
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn dispatch(mode: i32, delta: i32) -> i32;
}

thread_local! {
    static TARGET: Cell<*const RefCell<Inner>> = const { Cell::new(std::ptr::null()) };
    static LOAN: RefCell<Option<RefMut<'static, Inner>>> = const { RefCell::new(None) };
    static EVENTS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    static LAST: Cell<[u8; 3]> = const { Cell::new([0; 3]) };
    static DROPS: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
}

impl Drop for Inner {
    fn drop(&mut self) {
        DROPS.with_borrow_mut(|v| v.push(self.bytes.clone()));
    }
}

#[unsafe(no_mangle)]
extern "C" fn acquire_guard(token: u64) -> u64 {
    assert_eq!(token, 72);
    EVENTS.with_borrow_mut(|v| v.push("borrow"));
    // SAFETY: exercise keeps both strong references until LOAN is cleared.
    let target = unsafe { TARGET.get().as_ref().unwrap() };
    let Ok(guard) = target.try_borrow_mut() else {
        return 0;
    };
    assert!(LOAN.replace(Some(guard)).is_none());
    305
}

#[unsafe(no_mangle)]
extern "C" fn execute(id: u64, delta: i32, a: u8, b: u8, c: u8) -> i64 {
    assert_eq!(id, 305);
    EVENTS.with_borrow_mut(|v| v.push("execute"));
    // SAFETY: same allocation and lifetime as acquire_guard.
    let target = unsafe { TARGET.get().as_ref().unwrap() };
    assert!(target.try_borrow().is_err());
    assert!(target.try_borrow_mut().is_err());
    let mut data = [a, b, c];
    let result = catch_unwind(AssertUnwindSafe(|| {
        LOAN.with_borrow_mut(|loan| loan.as_mut().unwrap().adjust(delta, &mut data))
    }));
    let tag = match result {
        Ok(Ok(n)) => {
            assert_eq!(n, i32::from(data[0]));
            0
        }
        Ok(Err(Error::Negative(n))) => {
            assert_eq!(n, i32::from(data[0]));
            1
        }
        Ok(Err(Error::Zero("null"))) => 2,
        Ok(Err(Error::Zero(_))) => unreachable!(),
        Err(_) => 3,
    };
    LAST.set(data);
    tag * 256 + i64::from(data[0])
}

#[unsafe(no_mangle)]
extern "C" fn release_guard(id: u64) -> i32 {
    assert_eq!(id, 305);
    EVENTS.with_borrow_mut(|v| v.push("release"));
    drop(LOAN.take().unwrap());
    1
}

fn exercise(port: bool, mode: i32) -> Vec<(Option<i32>, i32, Vec<u8>, [u8; 3])> {
    let mut w = Wrapper(Rc::new(RefCell::new(Inner {
        count: 31,
        bytes: vec![127],
    })));
    let alias = w.0.clone();
    TARGET.set(Rc::as_ptr(&alias));
    let mut trace = Vec::new();
    for (step, delta) in [31, 32, 19, 0, -1, -2, 3].into_iter().enumerate() {
        let read = (step == 0).then(|| alias.borrow());
        let write = (step == 1).then(|| alias.borrow_mut());
        let mut data = [1, 0, 255];
        let outcome = if port {
            LAST.set(data);
            // SAFETY: entered Blood on this thread, scalar ABI only.
            let (value, trap) = unsafe { (dispatch(mode, delta), blood_last_trap_code()) };
            assert!(LOAN.take().is_none());
            let events = EVENTS.take();
            if step < 2 {
                assert_eq!(events, ["borrow"]);
            } else {
                assert_eq!(events, ["borrow", "execute", "release"]);
            }
            data = LAST.get();
            (trap == 0).then_some(value)
        } else {
            catch_unwind(AssertUnwindSafe(|| {
                let result = match mode {
                    0 => plain(&mut w, delta, &mut data),
                    1 | 2 => tagged(&mut w, delta, &mut data, 9u8),
                    4 => Ok(recover(&mut w, &mut data, delta)),
                    5 => {
                        ignore(&mut w, &mut data, delta);
                        Ok(0)
                    }
                    _ => outer(&mut w, delta, &mut data, 9),
                };
                let value = match result {
                    Ok(count) => count,
                    Err(Error::Zero(text)) => {
                        assert_eq!(text, "null");
                        1024
                    }
                    Err(Error::Negative(count)) => count + 512,
                };
                value * 256 + i32::from(data[0])
            }))
            .ok()
        };
        drop((read, write));
        assert!(Rc::ptr_eq(&w.0, &alias));
        assert_eq!(Rc::strong_count(&alias), 2);
        let state = alias.borrow_mut();
        trace.push((outcome, state.count, state.bytes.clone(), data));
    }
    TARGET.set(std::ptr::null());
    drop(w);
    assert!(DROPS.take().is_empty());
    drop(alias);
    assert_eq!(DROPS.take(), [trace.last().unwrap().2.clone()]);
    trace
}

fn main() {
    // SAFETY: matching entry and exit on this thread.
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..=5 {
        assert_eq!(exercise(false, mode), exercise(true, mode));
    }
    unsafe { blood_thread_leave() };
}

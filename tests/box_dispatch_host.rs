// Appended to the source in test_optional_box_dispatch.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn boxed(token: u64, mode: i32, n: i32) -> i32;
}

// SAFETY: boxed receives a unique Machine pointer from run. Each callback
// runs synchronously and finishes its borrow before returning to Blood.
#[unsafe(no_mangle)]
extern "C" fn has_engine(token: u64) -> i32 {
    i32::from(unsafe { &*(token as *const Machine) }.inner.is_some())
}

#[unsafe(no_mangle)]
extern "C" fn clear_engine(token: u64) -> i32 {
    let w = unsafe { &mut *(token as *mut Machine) };
    i32::from(catch_unwind(AssertUnwindSafe(|| w.inner = None)).is_ok())
}

#[unsafe(no_mangle)]
extern "C" fn step_engine(token: u64, n: i32, a: u8, b: u8) -> i64 {
    let w = unsafe { &mut *(token as *mut Machine) };
    assert_eq!([a, b], [128, 0]);
    let engine = w.inner.as_mut().unwrap();
    let mut data = [a, b];
    let result = catch_unwind(AssertUnwindSafe(|| engine.step(n, &mut data)));
    let value = result.unwrap_or(9999);
    i64::from(value) * 256 + i64::from(data[0])
}

fn run(port: bool, mode: i32, start: i32) -> Vec<(Option<i32>, Option<i32>, Vec<i32>)> {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut w = Machine {
        inner: Some(Box::new(Engine {
            log: log.clone(),
            count: start,
        })),
        index: 500,
    };
    let identity = w.inner.as_deref().unwrap() as *const Engine;
    let mut trace = Vec::new();
    for (op, n) in [
        (4, 0),
        (mode, 3),
        (mode, 2),
        (mode, 13),
        (mode, 1),
        (5, 0),
        (4, 0),
        (mode, 5),
        (5, 0),
    ] {
        let loan = (n == 2).then(|| log.borrow());
        let value = if port {
            let result = unsafe { boxed(&raw mut w as u64, op, n) };
            (unsafe { blood_last_trap_code() } == 0).then_some(result)
        } else {
            catch_unwind(AssertUnwindSafe(|| {
                let mut buf = [128, 0];
                let result = match op {
                    0 | 1 => tagged(&mut w, n, &mut buf, 9u8),
                    2 => outer(&mut w, n, &mut buf, 9),
                    3 => Ok(fallback(&mut w, n, &mut buf)),
                    4 => return i32::from(present(&w)),
                    5 => {
                        reset(&mut w);
                        return 0;
                    }
                    _ => unreachable!(),
                };
                let value = match result {
                    Ok(value) => value,
                    Err(Problem::Absent("missing")) => -8,
                    Err(_) => panic!("unexpected error"),
                };
                value * 256 + i32::from(buf[0])
            }))
            .ok()
        };
        drop(loan);
        assert_eq!(w.index, 500);
        let count = w.inner.as_deref().map(|inner| {
            assert!(std::ptr::eq(identity, inner));
            assert!(Rc::ptr_eq(&inner.log, &log));
            inner.count
        });
        trace.push((value, count, log.borrow().clone()));
    }
    assert!(w.inner.is_none());
    assert_eq!(Rc::strong_count(&log), 1);
    trace
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..4 {
        for count in [11, 58, 250] {
            assert_eq!(run(false, mode, count), run(true, mode, count));
        }
    }
    unsafe { blood_thread_leave() };
}

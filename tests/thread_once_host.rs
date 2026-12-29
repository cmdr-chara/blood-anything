// Appended to test_generic_thread_once. The provider owns the actual closure,
// RefMut and result until the corresponding Blood ticket is consumed.
use std::cell::RefMut;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn run_once(mode: i32, ticket: u64) -> u64;
}

type Reply = Result<Rc<Vec<u8>>, Vec<u8>>;
type Callback = Box<dyn FnOnce(&mut Data) -> Reply>;
type Guard = (RefMut<'static, Data>, Option<Callback>);
type Event = (u8, bool, bool);

thread_local! {
    static PENDING: RefCell<Option<Callback>> = RefCell::new(None);
    static ACTIVE: RefCell<Option<Guard>> = RefCell::new(None);
    static OUTPUT: RefCell<Option<Reply>> = RefCell::new(None);
    static EVENTS: RefCell<Vec<Event>> = RefCell::new(Vec::new());
}

fn record(code: u8) {
    let busy = STATE.with(|s| s.try_borrow_mut().is_err());
    EVENTS.with_borrow_mut(|v| v.push((code, busy, std::thread::panicking())));
}

struct Capture(u8);
impl Drop for Capture {
    fn drop(&mut self) {
        record(2);
        assert!(self.0 != 3 || std::thread::panicking(), "capture drop");
    }
}

#[unsafe(no_mangle)]
extern "C" fn once_action(op: i32, token: u64) -> u64 {
    match op {
        0 | 1 => {
            assert_eq!(token, 17);
            let callback = PENDING.take().unwrap();
            let slot = if op == 0 { &STATE } else { &BROKEN };
            let result = catch_unwind(AssertUnwindSafe(move || {
                slot.with(|cell| {
                    // SAFETY: ACTIVE stays on this thread and is emptied before
                    // the synchronous ABI call returns, including on traps.
                    let cell: &'static RefCell<Data> = unsafe { &*std::ptr::from_ref(cell) };
                    let guard = cell.borrow_mut();
                    assert!(ACTIVE.replace(Some((guard, Some(callback)))).is_none());
                })
            }));
            if result.is_ok() { 23 } else { 0 }
        }
        2 => {
            assert_eq!(token, 23);
            ACTIVE.with_borrow_mut(|active| {
                let (data, callback) = active.as_mut().unwrap();
                let callback = callback.take().unwrap();
                let Ok(result) = catch_unwind(AssertUnwindSafe(|| callback(data))) else {
                    return 0;
                };
                assert!(OUTPUT.replace(Some(result)).is_none());
                29
            })
        }
        3 => {
            assert_eq!(token, 23);
            let (guard, callback) = ACTIVE.take().unwrap();
            assert!(callback.is_none());
            drop(guard);
            1
        }
        _ => unreachable!(),
    }
}

#[derive(Debug, PartialEq)]
struct Outcome {
    result: Option<Reply>,
    state: Vec<u8>,
    events: Vec<Event>,
}

fn run(port: bool, mode: i32, scenario: u8) -> Outcome {
    STATE.with_borrow_mut(|s| s.bytes = vec![17, 0]);
    let source = Rc::new(vec![0, 255, scenario]);
    let bytes = source.clone();
    let capture = Capture(scenario);
    let callback: Callback = Box::new(move |s| {
        record(1);
        s.bytes.extend_from_slice(&bytes);
        assert_ne!(scenario, 2, "after write");
        drop(capture);
        if scenario == 1 {
            Err(s.bytes.clone())
        } else {
            Ok(bytes)
        }
    });
    let result = STATE.with(|s| {
        let _read = (scenario == 4).then(|| s.borrow());
        let _write = (scenario == 5).then(|| s.borrow_mut());
        if port {
            assert!(PENDING.replace(Some(callback)).is_none());
            let token = unsafe { run_once(mode, 17) };
            let trapped = unsafe { blood_last_trap_code() != 0 };
            assert!(ACTIVE.take().is_none() && PENDING.take().is_none());
            let reply = OUTPUT.take();
            assert_eq!(reply.is_none(), trapped);
            if !trapped {
                assert_eq!(token, 29);
            }
            reply
        } else {
            catch_unwind(AssertUnwindSafe(|| match mode {
                0 => direct(callback),
                1 => first(callback),
                2 => second(callback),
                3 => broken(callback),
                _ => unreachable!(),
            }))
            .ok()
        }
    });
    if let Some(Ok(v)) = &result {
        assert!(Rc::ptr_eq(v, &source));
    }
    assert_eq!(
        Rc::strong_count(&source),
        1 + usize::from(matches!(result, Some(Ok(_))))
    );
    record(3);
    Outcome {
        result,
        state: STATE.with_borrow_mut(|s| s.bytes.clone()),
        events: EVENTS.take(),
    }
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..4 {
        for scenario in 0..6 {
            assert_eq!(
                run(false, mode, scenario),
                run(true, mode, scenario),
                "{mode}/{scenario}"
            );
        }
    }
    unsafe { blood_thread_leave() };
}

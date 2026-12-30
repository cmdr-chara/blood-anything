// Appended to test_owned_thread_slots. The host consumes a single ticket
// before entering the real TLS initializer and catches panic at the ABI.
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn change(ticket: u64, mode: i32, fail: i32) -> i32;
}
enum Owned {
    Hook(Hook),
    Record(Registry),
    Text(Vec<String>),
}
#[unsafe(no_mangle)]
extern "C" fn replace_owned(ticket: u64, key: i32) -> i32 {
    let value = if ticket == 0 {
        None
    } else {
        Some(
            unsafe { &mut *(ticket as *mut Option<Owned>) }
                .take()
                .unwrap(),
        )
    };
    i32::from(
        catch_unwind(AssertUnwindSafe(|| match (key, value) {
            (0, None) => EVENTS.with(|s| *s.borrow_mut() = None),
            (0, Some(Owned::Hook(h))) => EVENTS.with(|s| *s.borrow_mut() = Some(h)),
            (1, Some(Owned::Hook(h))) => OTHER.with(|s| *s.borrow_mut() = Some(h)),
            (2, Some(Owned::Record(r))) => HOST.with(|s| *s.borrow_mut() = r),
            (3, Some(Owned::Text(t))) => BUFFER.with(|s| *s.borrow_mut() = t),
            _ => unreachable!(),
        }))
        .is_ok(),
    )
}
type Log = Rc<RefCell<Vec<(u8, bool, bool)>>>;
struct Capture {
    id: u8,
    events: Log,
    fail: bool,
}
impl Drop for Capture {
    fn drop(&mut self) {
        let busy = EVENTS.with(|slot| slot.try_borrow_mut().is_err());
        self.events
            .borrow_mut()
            .push((self.id, busy, std::thread::panicking()));
        assert!(!self.fail);
    }
}
fn hook(events: &Log, id: u8, fail: bool) -> Hook {
    let capture = Capture {
        id,
        events: events.clone(),
        fail,
    };
    Box::new(move |s| {
        let c = &capture;
        usize::from(c.id) + s.len()
    })
}
#[derive(PartialEq, Debug)]
struct Outcome {
    panic: bool,
    active: Option<usize>,
    alternate: Option<usize>,
    events: Vec<(u8, bool, bool)>,
}
fn run(port: bool, mode: i32, scenario: i32) -> Outcome {
    let events = Log::default();
    set(Some(hook(&events, 1, scenario == 1 && mode <= 5)));
    alternate(Some(hook(&events, 3, false)));
    let input = hook(&events, 7, false);
    let address = std::ptr::from_ref(&*input);
    let bytes = vec![String::from("a\0β🦊")];
    let text = bytes[0].as_ptr();
    let mut pending = match mode {
        0 => None,
        7 => Some(Owned::Record(Registry {
            handler: input,
            bytes: vec![0, 255],
        })),
        8 => Some(Owned::Text(bytes)),
        _ => Some(Owned::Hook(input)),
    };
    let fail = scenario == 4;
    let action = || {
        if port {
            let ticket = if pending.is_none() {
                0
            } else {
                &raw mut pending as u64
            };
            let tag = unsafe { change(ticket, mode, i32::from(fail)) };
            assert!(pending.is_none());
            let panic = unsafe { blood_last_trap_code() } != 0;
            if !panic {
                assert_eq!(tag, 42);
            }
            panic
        } else {
            catch_unwind(AssertUnwindSafe(|| {
                match (mode, pending.take()) {
                    (0, None) => set(None),
                    (1, Some(Owned::Hook(h))) => set(Some(h)),
                    (2 | 3, Some(Owned::Hook(h))) => assert_eq!(tagged(42u8, h), 42),
                    (4, Some(Owned::Hook(h))) => assert_eq!(inner(h, 42), 42),
                    (5, Some(Owned::Hook(h))) => assert_eq!(outer(h), 42),
                    (6, Some(Owned::Hook(h))) => alternate(Some(h)),
                    (7, Some(Owned::Record(r))) => install(r),
                    (8, Some(Owned::Text(t))) => buffer(t),
                    _ => unreachable!(),
                }
                assert!(!fail);
            }))
            .is_err()
        }
    };
    let panic = EVENTS.with(|s| {
        let _read = (scenario == 2).then(|| s.borrow());
        let _write = (scenario == 3).then(|| s.borrow_mut());
        let mut action = action;
        action()
    });
    let inspect = |slot: &Option<Hook>| {
        slot.as_ref().map(|h| {
            let result = h("Δ\0");
            if result == 10 {
                assert!(std::ptr::eq(address, &**h));
            }
            result
        })
    };
    let active = EVENTS.with_borrow(inspect);
    let alt = OTHER.with_borrow(inspect);
    if mode == 8 {
        let value = BUFFER.take();
        assert_eq!(value[0].as_ptr(), text);
        assert_eq!(value[0].as_bytes(), "a\0β🦊".as_bytes());
    }
    drop(EVENTS.take());
    drop(OTHER.take());
    let events = events.borrow().clone();
    Outcome {
        panic,
        active,
        alternate: alt,
        events,
    }
}
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    unsafe {
        assert_eq!(blood_thread_enter(), 0);
    }
    for mode in 0..9 {
        for scenario in 0..5 {
            let reference = run(false, mode, scenario);
            let translated = run(true, mode, scenario);
            assert_eq!(translated, reference);
        }
    }
    unsafe {
        blood_thread_leave();
    }
}

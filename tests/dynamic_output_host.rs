// Appended to test_dynamic_output's Rust source.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn construct(token: u64, mode: i32, n: i32) -> u64;
}

// Each step consumes the previous ticket. The state machine rejects a
// repeated move, an out-of-order allocation or an extra constructor.
enum Stage {
    Input(Payload),
    Cell(RefCell<Payload>),
    Shared(Rc<RefCell<Payload>>),
    Wrapped(Boxed),
    Numeric(Number),
    Object(Rc<dyn Dynamic>),
}
thread_local! {
    static CURRENT: RefCell<Option<(u64, Stage)>> = const { RefCell::new(None) };
}

fn store(ticket: u64, stage: Stage) -> u64 {
    assert!(CURRENT.replace(Some((ticket, stage))).is_none());
    ticket
}

#[unsafe(no_mangle)]
extern "C" fn number(value: i32) -> u64 {
    store(81, Stage::Numeric(Number(value)))
}

#[unsafe(no_mangle)]
extern "C" fn advance(token: u64, op: i32) -> u64 {
    let (ticket, stage) = CURRENT.take().unwrap();
    assert_eq!(ticket, token);
    let next = match (op, stage) {
        (1, Stage::Input(p)) => Stage::Cell(RefCell::new(p)),
        (2, Stage::Cell(c)) => Stage::Shared(Rc::new(c)),
        (3, Stage::Shared(rc)) => Stage::Wrapped(Boxed(rc)),
        (4, Stage::Wrapped(o)) => Stage::Object(Rc::new(o)),
        (4, Stage::Numeric(n)) => Stage::Object(Rc::new(n)),
        _ => unreachable!(),
    };
    store(token + 13, next)
}

fn call(mode: i32, value: i32, input: Option<Stage>) -> Atom {
    let token = input.map_or(0, |stage| store(43, stage));
    let id = unsafe { construct(token, mode, value) };
    assert_eq!(unsafe { blood_last_trap_code() }, 0);
    let (ticket, Stage::Object(object)) = CURRENT.take().unwrap() else {
        unreachable!()
    };
    assert_eq!(ticket, id);
    Atom::Object(object)
}

fn exercise(port: bool, mode: i32, value: i32) -> (Vec<u8>, bool) {
    let data = Rc::new(RefCell::new(vec![value as u8, 0, 255]));
    let guard = data.borrow_mut();
    let mut shared = None;
    let atom = match mode {
        0..=3 => {
            let payload = Payload(data.clone());
            if port {
                call(mode, value, Some(Stage::Input(payload)))
            } else {
                match mode {
                    0 | 1 => convert(payload, 1u8),
                    2 => middle(payload),
                    _ => outer(payload),
                }
            }
        }
        4 => {
            let existing = Rc::new(RefCell::new(Payload(data.clone())));
            shared = Some(existing.clone());
            let _borrow = existing.borrow_mut();
            if port {
                call(mode, value, Some(Stage::Shared(existing.clone())))
            } else {
                alias(existing.clone())
            }
        }
        5 if port => call(mode, value, None),
        5 => integer(value),
        _ if port => call(mode, value, Some(Stage::Numeric(Number(value)))),
        _ => existing(Number(value)),
    };
    drop(guard);
    let Atom::Object(object) = atom else {
        unreachable!()
    };
    assert_eq!(Rc::strong_count(&object), 1);
    if mode < 5 {
        let boxed = object.inspect().downcast_ref::<Boxed>().unwrap();
        if let Some(original) = shared {
            assert!(Rc::ptr_eq(&original, &boxed.0));
            assert_eq!(Rc::strong_count(&original), 2);
        }
        assert_eq!(Rc::strong_count(&boxed.0), 1);
        let payload = boxed.0.borrow();
        assert!(Rc::ptr_eq(&payload.0, &data));
        assert_eq!(Rc::strong_count(&data), 2);
        payload.0.borrow_mut().push(9);
    } else {
        assert_eq!(object.inspect().downcast_ref::<Number>().unwrap().0, value);
    }
    let panicked = catch_unwind(AssertUnwindSafe(|| drop(object))).is_err();
    assert_eq!(panicked, mode < 5 && value as u8 == 1);
    (Rc::try_unwrap(data).unwrap().into_inner(), panicked)
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..7 {
        for value in [i32::MIN, -27, 0, 1, i32::MAX] {
            assert_eq!(exercise(false, mode, value), exercise(true, mode, value));
        }
    }
    unsafe { blood_thread_leave() };
}

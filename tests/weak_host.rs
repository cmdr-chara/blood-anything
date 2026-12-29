// Appended to the Weak field fixture.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn weak_call(token: u64, mode: i32) -> i32;
}

thread_local! {
    static MESSAGE: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static DROPS: RefCell<Vec<(Vec<u8>, bool)>> = const { RefCell::new(Vec::new()) };
}

impl Drop for Node {
    fn drop(&mut self) {
        DROPS.with_borrow_mut(|v| v.push((self.bytes.take(), std::thread::panicking())));
    }
}

#[derive(Debug, Default, PartialEq)]
struct Outcome {
    access: Option<(bool, usize, usize, bool)>,
    drops: Vec<(Vec<u8>, bool)>,
    message: Vec<u8>,
    result: Option<i32>,
}

struct Probe<'a> {
    frame: &'a Frame,
    owner: Option<Rc<Node>>,
    other: Option<Rc<Node>>,
    ticket: Option<Rc<Node>>,
    outcome: Outcome,
    calls: usize,
}

impl Probe<'_> {
    fn use_owner(&mut self, node: &Rc<Node>) {
        drop(self.owner.take());
        drop(self.other.take());
        let modified = node.bytes.try_borrow_mut().map(|mut b| b.push(255)).is_ok();
        self.outcome.access = Some((
            self.frame.first.as_ptr() == Rc::as_ptr(node),
            Rc::strong_count(node),
            Rc::weak_count(node),
            modified,
        ));
    }
}

// Each callback has exclusive access to the stack-local probe until it returns.
#[unsafe(no_mangle)]
extern "C" fn weak_acquire(token: u64, op: i32) -> u64 {
    let p = unsafe { &mut *(token as *mut Probe) };
    p.calls += 1;
    assert!(p.ticket.is_none());
    p.ticket = match op {
        0 => p.frame.first.upgrade(),
        1 => p.frame.nested.weak.upgrade(),
        2 => match catch_unwind(AssertUnwindSafe(|| p.frame.slot.borrow().upgrade())) {
            Ok(result) => result,
            Err(_) => return 1,
        },
        _ => unreachable!(),
    };
    if p.ticket.is_some() { token } else { 0 }
}

#[unsafe(no_mangle)]
extern "C" fn weak_message(b: u8) {
    MESSAGE.with_borrow_mut(|v| v.push(b));
}

#[unsafe(no_mangle)]
extern "C" fn weak_use(ticket: u64) {
    let p = unsafe { &mut *(ticket as *mut Probe) };
    let handle = p.ticket.take().unwrap();
    p.use_owner(&handle);
    p.ticket = Some(handle);
}

#[unsafe(no_mangle)]
extern "C" fn weak_release(ticket: u64) {
    let p = unsafe { &mut *(ticket as *mut Probe) };
    drop(p.ticket.take().unwrap());
}

fn run(port: bool, mode: i32, scenario: i32) -> Outcome {
    let node = |n| {
        Rc::new(Node {
            bytes: RefCell::new(vec![0, n]),
        })
    };
    let first = node(1);
    let next = if scenario == 1 {
        first.clone()
    } else {
        node(2)
    };
    let frame = Frame {
        first: Rc::downgrade(&first),
        nested: Rc::new(Nested {
            weak: Rc::downgrade(&next),
        }),
        slot: RefCell::new(Rc::downgrade(&first)),
    };
    let conflict = (scenario == 4).then(|| frame.slot.borrow_mut());
    let held = (scenario == 5).then(|| first.clone());
    let loan = held.as_ref().map(|n| n.bytes.borrow_mut());
    let mut p = Probe {
        frame: &frame,
        owner: (scenario != 2).then_some(first),
        other: (scenario != 3).then_some(next),
        ticket: None,
        outcome: Outcome::default(),
        calls: 0,
    };

    if port {
        let result = unsafe { weak_call(&raw mut p as u64, mode) };
        assert_eq!(p.calls, 1);
        if unsafe { blood_last_trap_code() } == 0 {
            assert!(p.ticket.is_none());
            p.outcome.result = Some(result);
        } else if let Some(node) = p.ticket.take() {
            // The host converts a failed invocation to unwind with the ticket live.
            let _ = catch_unwind(AssertUnwindSafe(move || {
                let _owner = node;
                panic!("caller");
            }));
        }
        p.outcome.message = MESSAGE.take();
    } else {
        let result = catch_unwind(AssertUnwindSafe(|| {
            let owner = match mode {
                0 | 1 => recover(&frame, 5u8),
                2 => inner(&frame),
                3 | 9 => outer(&frame),
                4 | 5 => Some(require(&frame, 7u16)),
                6 => Some(middle(&frame)),
                7 | 10 => Some(must(&frame)),
                _ => guarded(&frame),
            };
            let Some(node) = owner else { return 0 };
            p.use_owner(&node);
            assert!(mode < 9);
            1
        }));
        match result {
            Ok(v) => p.outcome.result = Some(v),
            Err(payload) if matches!(mode, 4..=7 | 10) && scenario == 3 => {
                p.outcome.message = payload
                    .downcast_ref::<String>()
                    .unwrap()
                    .as_bytes()
                    .to_vec();
            }
            Err(_) => {}
        }
    }
    drop(conflict);
    assert!(frame.slot.try_borrow_mut().is_ok());
    drop(loan);
    drop(held);
    drop(p.owner);
    drop(p.other);
    p.outcome.drops = DROPS.take();
    assert_eq!(frame.first.strong_count(), 0);
    assert_eq!(frame.nested.weak.strong_count(), 0);
    p.outcome
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..12 {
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

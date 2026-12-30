// Linked to the generated Blood program by test_borrowed_field_arguments.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn relay_event(panel: u64, el: u64, ctx: u64, mode: i32, n: i32) -> i32;
}

struct Probe<'a> {
    panel: &'a Panel,
    loan: Option<&'a Handler>,
    selected: Option<i32>,
    invoked: bool,
}

#[unsafe(no_mangle)]
extern "C" fn select_handler(token: u64, slot: i32) -> u64 {
    // Synchronous callbacks only, while the exclusive loan of the probe is live.
    let probe = unsafe { &mut *(token as *mut Probe) };
    assert_eq!(probe.selected.replace(slot), None);
    probe.loan = Some(if slot == 0 {
        &probe.panel.left
    } else {
        &probe.panel.right
    });
    token
}

#[unsafe(no_mangle)]
extern "C" fn call_handler(ticket: u64, el: u64, ctx: u64, n: i32) -> i32 {
    // The selected field is shared. Only the context has an exclusive borrow.
    let probe = unsafe { &mut *(ticket as *mut Probe) };
    let element = unsafe { &*(el as *const Element) };
    let context = unsafe { &mut *(ctx as *mut Context) };
    let handler = probe.loan.take().unwrap();
    probe.invoked = true;
    catch_unwind(AssertUnwindSafe(|| handler.event(element, context, n))).map_or(-1, i32::from)
}

#[derive(Debug, PartialEq)]
struct Outcome {
    result: Option<bool>,
    calls: u32,
    clicks: i32,
    bytes: [Vec<u8>; 4],
    counts: [usize; 4],
}

fn exercise(port: bool, mode: i32, n: i32, alias: u8, locked: bool, enabled: bool) -> Outcome {
    let bytes = |id| Rc::new(RefCell::new(vec![id]));
    let left = bytes(1);
    let right = if alias == 1 { left.clone() } else { bytes(2) };
    let element = Element {
        bytes: match alias {
            2 => left.clone(),
            3 => right.clone(),
            _ => bytes(3),
        },
        clicks: Cell::new(11),
    };
    let mut context = Context {
        bytes: if alias == 4 {
            element.bytes.clone()
        } else {
            bytes(4)
        },
        calls: 7,
    };
    let panel = Panel {
        left: Handler {
            enabled: Cell::new(enabled),
            history: left,
        },
        right: Handler {
            enabled: Cell::new(enabled),
            history: right,
        },
    };
    let guard = locked.then(|| element.bytes.borrow());
    let result = if port {
        let mut probe = Probe {
            panel: &panel,
            loan: None,
            selected: None,
            invoked: false,
        };
        let result = unsafe {
            relay_event(
                &raw mut probe as u64,
                &raw const element as u64,
                &raw mut context as u64,
                mode,
                n,
            )
        };
        assert_eq!(probe.selected, Some(i32::from(mode == 4)));
        assert!(probe.invoked && probe.loan.is_none());
        (unsafe { blood_last_trap_code() } == 0).then_some(result != 0)
    } else {
        catch_unwind(AssertUnwindSafe(|| match mode {
            0 | 1 => event(&panel, &element, &mut context, n, 3u8),
            2 => middle(&panel, &element, &mut context, n),
            3 => outer(&panel, &element, &mut context, n),
            _ => other(&panel, &element, &mut context, n),
        }))
        .ok()
    };
    drop(guard);
    let buffers = [
        &panel.left.history,
        &panel.right.history,
        &element.bytes,
        &context.bytes,
    ];
    Outcome {
        result,
        calls: context.calls,
        clicks: element.clicks.get(),
        bytes: buffers.map(|b| b.borrow_mut().clone()),
        counts: buffers.map(Rc::strong_count),
    }
}
fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) }
    for mode in 0..5 {
        for n in [i32::MIN, 13, i32::MAX] {
            for alias in 0..5 {
                for locked in [false, true] {
                    for enabled in [false, true] {
                        assert_eq!(
                            exercise(true, mode, n, alias, locked, enabled),
                            exercise(false, mode, n, alias, locked, enabled)
                        );
                    }
                }
            }
        }
    }
    unsafe { blood_thread_leave() }
}

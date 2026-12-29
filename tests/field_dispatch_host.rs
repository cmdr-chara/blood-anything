// Appended to test_field_dispatch's Rust fixture.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn relay(token: u64, mode: i32, x: i32, y: i32) -> i64;
}

struct Probe<'a> {
    panel: Panel<'a>,
    fixed: Fixed,
    loan: Option<i32>,
    calls: usize,
}

// The token names a live stack probe for one synchronous call. Exactly
// one reborrow can be outstanding. No references cross the ABI.
#[unsafe(no_mangle)]
extern "C" fn select_field(token: u64, index: i32) -> u64 {
    let p = unsafe { &mut *(token as *mut Probe) };
    assert!(p.loan.replace(index).is_none());
    token
}

fn encode(r: Result<i32, u8>) -> i64 {
    r.map(i64::from)
        .unwrap_or_else(|e| (1_i64 << 31) + i64::from(e))
}

#[unsafe(no_mangle)]
extern "C" fn run_field(token: u64, x: i32, y: i32) -> i64 {
    let p = unsafe { &mut *(token as *mut Probe) };
    p.calls += 1;
    let index = p.loan.take().unwrap();
    catch_unwind(AssertUnwindSafe(|| match index {
        0 => encode(p.panel.left.change(x, y)),
        1 => encode(p.panel.right.change(x, y)),
        2 => encode(p.fixed.0.change(x, y)),
        3 => p.fixed.0.read(x).map(i64::from).unwrap_or(1_i64 << 31),
        _ => unreachable!(),
    }))
    .unwrap_or(1_i64 << 32)
}

fn exercise(blood: bool) -> Vec<(Option<i64>, i32, i32, i32, Vec<u8>)> {
    let mut log = vec![];
    let bytes = std::rc::Rc::new(std::cell::RefCell::new(vec![255, 0, 128]));
    let mut left = Part(Cell::new(7), bytes.clone());
    let mut right = Part(Cell::new(-13), bytes.clone());
    let mut probe = Probe {
        panel: Panel {
            left: &mut left,
            right: &mut right,
        },
        fixed: Fixed(Part(Cell::new(41), bytes.clone())),
        loan: None,
        calls: 0,
    };
    for mode in 0..7 {
        for (x, y) in [
            (17, 2),
            (9, 9),
            (-4, -4),
            (-7, -7),
            (8, 1),
            (i32::MAX, 13),
            (-8, 7),
        ] {
            let conflict = (x == 8).then(|| bytes.borrow_mut());
            let result = if blood {
                let value = unsafe { relay(&raw mut probe as u64, mode, x, y) };
                assert!(probe.loan.is_none());
                assert_eq!(probe.calls, log.len() + 1);
                (unsafe { blood_last_trap_code() } == 0).then_some(value)
            } else {
                catch_unwind(AssertUnwindSafe(|| match mode {
                    0 | 1 => encode(apply(&mut probe.panel, x, y, 2u8)),
                    2 => encode(middle(&mut probe.panel, x, y)),
                    3 => encode(outer(&mut probe.panel, x, y)),
                    4 => encode(second(&mut probe.panel, x, y)),
                    5 => encode(direct(&mut probe.fixed, x, y)),
                    _ => fixed(&probe.fixed, x).map(i64::from).unwrap_or(1_i64 << 31),
                }))
                .ok()
            };
            drop(conflict);
            let snapshot = bytes.borrow_mut().clone();
            log.push((
                result,
                probe.panel.left.read(0).unwrap(),
                probe.panel.right.read(0).unwrap(),
                probe.fixed.0.0.get(),
                snapshot,
            ));
        }
    }
    log
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    assert_eq!(exercise(false), exercise(true));
    unsafe { blood_thread_leave() };
}

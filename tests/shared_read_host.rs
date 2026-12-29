// Appended to test_shared_read's Rust source.
use std::cell::Ref;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn shared_read(token: u64, mode: i32, x: i32, y: i32) -> i32;
}

enum Loan<'a> {
    Data(Ref<'a, Data>),
    Label(Ref<'a, Option<String>>),
    Active(Ref<'a, Option<Handle>>),
}

struct Probe<'a> {
    store: &'a Store,
    guard: Option<Loan<'a>>,
    op: i32,
    owner: Option<Handle>,
    group: Option<Vec<Handle>>,
}

// The token names a stack probe for one synchronous export. Host callbacks
// run serially. The live guard is held in the probe until read consumes it.
#[unsafe(no_mangle)]
extern "C" fn acquire(token: u64, op: i32) -> i32 {
    let p = unsafe { &mut *(token as *mut Probe) };
    assert!(p.guard.is_none());
    p.op = op;
    p.guard = match op {
        0 | 3 | 6..=9 => p.store.first.try_borrow().ok().map(Loan::Data),
        1 | 2 => p.store.second.try_borrow().ok().map(Loan::Data),
        4 => p.store.label.try_borrow().ok().map(Loan::Label),
        5 => p.store.active.try_borrow().ok().map(Loan::Active),
        _ => unreachable!(),
    };
    i32::from(p.guard.is_some())
}

#[unsafe(no_mangle)]
extern "C" fn consume(token: u64, a: i32, b: i32) -> i64 {
    let p = unsafe { &mut *(token as *mut Probe) };
    let loan = p.guard.take().unwrap();
    catch_unwind(AssertUnwindSafe(|| match loan {
        Loan::Data(g) if p.op == 3 => {
            assert!(p.store.first.try_borrow_mut().is_err());
            g.compute(a, b) as i64
        }
        Loan::Data(g) if p.op >= 6 => {
            assert!(p.store.first.try_borrow_mut().is_err());
            match p.op {
                6 => {
                    p.owner = g.parent.clone().map(|link| link.0);
                    i64::from(p.owner.is_some())
                }
                7 => {
                    p.group = Some(g.group.clone());
                    23
                }
                8 => g.group.len() as i64,
                9 => i64::from(g.parent.is_some()),
                _ => unreachable!(),
            }
        }
        Loan::Data(g) => g.value as i64,
        Loan::Label(g) => i64::from(g.clone().as_deref() == Some("鹿")),
        Loan::Active(g) => {
            p.owner = g.clone();
            i64::from(p.owner.is_some())
        }
    }))
    .unwrap_or(i64::MIN)
}

fn exercise(port: bool, alias: bool) -> Vec<(Option<i32>, u32)> {
    let cell = |value| {
        Rc::new(RefCell::new(Data {
            value,
            trace: Cell::new(0),
            parent: None,
            group: vec![],
            manual: None,
        }))
    };
    let first = cell(i32::MAX);
    let second = if alias { first.clone() } else { cell(-71) };
    let store = Store {
        first,
        second,
        label: RefCell::default(),
        active: RefCell::default(),
    };
    let mut trace = Vec::new();
    let child = cell(11);
    for mode in 0..16 {
        for case in 0..6 {
            {
                let mut data = store.first.borrow_mut();
                data.parent = (case != 0).then(|| Link(child.clone()));
                data.group = vec![child.clone(); case];
            }
            let x = 35;
            let y = if case == 4 { 13 } else { -23 };
            let _shared = (case == 1).then(|| store.first.borrow());
            let _exclusive = (case == 2).then(|| store.first.borrow_mut());
            let _other = (case == 3).then(|| store.second.borrow_mut());
            let _label = (case == 3).then(|| store.label.borrow_mut());
            let _active = (case == 3).then(|| store.active.borrow_mut());
            let mut probe = Probe {
                store: &store,
                guard: None,
                op: -1,
                owner: None,
                group: None,
            };
            let before = Rc::strong_count(&store.first);
            let value = if port {
                let n = unsafe { shared_read(&raw mut probe as u64, mode, x, y) };
                assert!(probe.guard.is_none());
                (unsafe { blood_last_trap_code() } == 0).then_some(n)
            } else {
                catch_unwind(AssertUnwindSafe(|| match mode {
                    0 => left(&store),
                    1 => right(&store),
                    2 => nested(&Window(&store)),
                    3 | 4 => tagged(&store, x, y, 2u8),
                    5 => middle(&store, x, y),
                    6 => outer(&store, x, y),
                    7 => i32::from(read_label(&store).as_deref() == Some("鹿")),
                    8 => {
                        probe.owner = active(&store);
                        i32::from(probe.owner.is_some())
                    }
                    9..=12 => {
                        probe.owner = match mode {
                            11 => link(&store),
                            12 => link_outer(&store),
                            _ => parent(&store, 1u8),
                        }
                        .map(|link| link.0);
                        i32::from(probe.owner.is_some())
                    }
                    13 => {
                        probe.group = Some(group(&store));
                        23
                    }
                    14 => count(&store) as i32,
                    _ => i32::from(present(&store)),
                }))
                .ok()
            };
            let initial = case + 1 + usize::from(case != 0);
            if let Some(group) = probe.group {
                assert_eq!(value, Some(23));
                assert_eq!(group.len(), case);
                assert!(group.iter().all(|h| Rc::ptr_eq(h, &child)));
                assert_eq!(Rc::strong_count(&child), initial + case);
            }
            if let Some(owner) = probe.owner {
                if mode == 8 {
                    assert!(Rc::ptr_eq(&owner, &store.first));
                    assert_eq!(Rc::strong_count(&owner), before + 1);
                } else {
                    assert_eq!(value, Some(1));
                    assert!(Rc::ptr_eq(&owner, &child));
                    assert_eq!(Rc::strong_count(&child), initial + 1);
                }
            }
            assert_eq!(Rc::strong_count(&child), initial);
            assert_eq!(Rc::strong_count(&store.first), before);
            drop((_shared, _exclusive, _other, _label, _active));
            let changes = store.first.borrow_mut().trace.get();
            assert!(store.second.try_borrow_mut().is_ok());
            *store.label.borrow_mut() = Some("鹿".to_owned());
            *store.active.borrow_mut() = (case != 5).then(|| store.first.clone());
            trace.push((value, changes));
        }
    }
    trace
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for alias in [false, true] {
        assert_eq!(exercise(false, alias), exercise(true, alias));
    }
    unsafe { blood_thread_leave() };
}

// Appended to the opaque field fixture.
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn loan(token: u64, mode: i32) -> i32;
}

enum Loan<'a> {
    Field(&'a Node),
    Slice(&'a [Node]),
    Slot(&'a Option<Node>),
}

#[derive(PartialEq, Debug)]
struct Observation {
    source: &'static str,
    elements: Vec<(bool, usize, bool)>,
}

impl Loan<'_> {
    fn inspect(self, store: &Store) -> Observation {
        let (source, nodes) = match self {
            Self::Field(n) => {
                let field = if ptr::eq(n, &store.first) {
                    "first"
                } else {
                    assert!(ptr::eq(n, store.selected.as_ref().unwrap()));
                    "payload"
                };
                (field, std::slice::from_ref(n))
            }
            Self::Slice(nodes) => {
                assert!(ptr::eq(nodes, store.list.as_slice()));
                ("buffer", nodes)
            }
            Self::Slot(slot) => {
                assert!(ptr::eq(slot, &store.selected));
                ("slot", slot.as_slice())
            }
        };
        let elements = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let updated =
                    n.0.try_borrow_mut()
                        .map(|mut v| v.push(0x80 + i as u8))
                        .is_ok();
                (
                    Rc::ptr_eq(&store.first.0, &n.0),
                    Rc::strong_count(&n.0),
                    updated,
                )
            })
            .collect();
        Observation { source, elements }
    }
}

struct Probe<'a> {
    store: &'a Store,
    pending: Option<Loan<'a>>,
    result: Option<Observation>,
    calls: usize,
}

// The store outlives the probe, including the Blood trap boundary.
#[unsafe(no_mangle)]
extern "C" fn lend_field(token: u64, op: i32) -> u64 {
    let p = unsafe { &mut *(token as *mut Probe) };
    p.calls += 1;
    p.pending = match op {
        0 => Some(Loan::Field(&p.store.first)),
        1 => Some(Loan::Slice(&p.store.list)),
        2 => p.store.selected.as_ref().map(Loan::Field),
        3 => Some(Loan::Slot(&p.store.selected)),
        _ => unreachable!(),
    };
    if p.pending.is_some() { token } else { 0 }
}

#[unsafe(no_mangle)]
extern "C" fn release_field(ticket: u64) {
    let p = unsafe { &mut *(ticket as *mut Probe) };
    p.result = Some(p.pending.take().unwrap().inspect(p.store));
}

fn run(store: &Store, mode: i32, blood: bool) -> Option<Option<Observation>> {
    if blood {
        let mut p = Probe {
            store,
            pending: None,
            result: None,
            calls: 0,
        };
        let status = unsafe { loan(&raw mut p as u64, mode) };
        assert_eq!(p.calls, 1);
        if unsafe { blood_last_trap_code() } != 0 {
            assert!(matches!(
                (mode, p.pending.take()),
                (10, Some(Loan::Field(_))) | (11, Some(Loan::Slice(_)))
            ));
            return None;
        }
        assert!(p.pending.is_none());
        assert_eq!(status, i32::from(p.result.is_some()));
        return Some(p.result);
    }
    catch_unwind(AssertUnwindSafe(|| {
        let live = match mode {
            0 | 1 => Some(Loan::Field(first(store, 2u8))),
            2 => Some(Loan::Field(inner(store))),
            3 | 10 => Some(Loan::Field(outer(store))),
            4 | 5 => Some(Loan::Slice(list(store, 3u16))),
            6 => Some(Loan::Slice(middle(store))),
            7 | 11 => Some(Loan::Slice(end(store))),
            8 => maybe(store).map(Loan::Field),
            9 => Some(Loan::Slot(cell(store))),
            _ => unreachable!(),
        };
        assert!(mode < 10, "caller fault");
        live.map(|v| v.inspect(store))
    }))
    .ok()
}

fn exercise(
    blood: bool,
    variant: usize,
    mode: i32,
    held: bool,
) -> (Option<Option<Observation>>, Vec<u8>, Vec<u8>) {
    let a = Rc::new(RefCell::new(vec![0, 255]));
    let b = Rc::new(RefCell::new(vec![42]));
    let mut store = Store {
        first: Node(a.clone()),
        selected: match variant {
            0 => None,
            1 => Some(Node(a.clone())),
            _ => Some(Node(b.clone())),
        },
        list: if variant == 0 {
            Vec::with_capacity(4)
        } else {
            vec![Node(b.clone()), Node(a.clone()), Node(a.clone())]
        },
        metadata: Vec::new(),
    };
    let counts = || (Rc::strong_count(&a), Rc::strong_count(&b));
    let before = counts();
    let guard = held.then(|| a.borrow_mut());
    let result = run(&store, mode, blood);
    assert_eq!(counts(), before);
    drop(guard);
    store.list.clear();
    drop(store);
    assert_eq!(counts(), (1, 1));
    (result, a.take(), b.take())
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for variant in 0..3 {
        for mode in 0..12 {
            for held in [false, true] {
                assert_eq!(
                    exercise(false, variant, mode, held),
                    exercise(true, variant, mode, held)
                );
            }
        }
    }
    unsafe { blood_thread_leave() };
}

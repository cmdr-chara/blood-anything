// Appended to test_guarded_lookup. The probe and its Ref are scoped to
// one synchronous export. The selected entry can alias other entries.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn query(token: u64, mode: i32, index: i32, i: u64) -> i32;
}

const TEXT: &str = "界\0β";
enum Loan<'a> {
    Events(Ref<'a, Vec<Rc<Item>>>),
    Grid(Ref<'a, Grid>),
    One(Ref<'a, Rc<Item>>),
    Two(Ref<'a, Pair>),
}

struct Probe<'a> {
    store: &'a Store,
    loan: Option<Loan<'a>>,
    result: Vec<Rc<Item>>,
    phase: i32,
    op: i32,
}

#[unsafe(no_mangle)]
extern "C" fn start_query(token: u64, op: i32) -> bool {
    let p = unsafe { &mut *(token as *mut Probe) };
    assert_eq!((p.op, p.phase), (op, 0));
    p.phase = 1;
    p.loan = if op == 0 {
        p.store.events.try_borrow().ok().map(Loan::Events)
    } else {
        p.store.grid.try_borrow().ok().map(Loan::Grid)
    };
    p.loan.is_some()
}

#[unsafe(no_mangle)]
extern "C" fn select_query(token: u64, i: u64, a: i32, b: i32) -> i32 {
    let p = unsafe { &mut *(token as *mut Probe) };
    assert_eq!(p.phase, 1);
    p.phase = 2;
    let loan = p.loan.take().unwrap();
    let result = catch_unwind(AssertUnwindSafe(|| match (p.op, loan) {
        (0, Loan::Events(g)) => Ref::filter_map(g, |v| v.get(i as usize))
            .ok()
            .map(Loan::One),
        (1, Loan::Grid(g)) => Ref::filter_map(g, |v| v.list.get(i as usize))
            .ok()
            .map(Loan::One),
        (2, Loan::Grid(g)) => Ref::filter_map(g, |v| v.by_key.get(&(a, b)))
            .ok()
            .map(Loan::One),
        (3, Loan::Grid(g)) => Ref::filter_map(g, |v| v.by_name.get(if a == 1 { TEXT } else { "" }))
            .ok()
            .map(Loan::Two),
        (4, Loan::Grid(g)) => Ref::filter_map(g, |v| v.find(a)).ok().map(Loan::One),
        _ => unreachable!(),
    }));
    let Ok(selected) = result else { return -1 };
    p.loan = selected;
    i32::from(p.loan.is_some())
}

#[unsafe(no_mangle)]
extern "C" fn copy_query(token: u64) -> i32 {
    let p = unsafe { &mut *(token as *mut Probe) };
    assert_eq!(p.phase, 2);
    p.phase = 3;
    match p.loan.take().unwrap() {
        Loan::One(value) => {
            if p.op == 0 {
                assert!(p.store.events.try_borrow_mut().is_err());
            } else {
                assert!(p.store.grid.try_borrow_mut().is_err());
            }
            p.result.push(value.clone());
        }
        Loan::Two(value) => {
            assert!(p.store.grid.try_borrow_mut().is_err());
            let Pair(a, b) = value.clone();
            p.result.extend([a, b]);
        }
        _ => unreachable!(),
    }
    p.result[0].0
}

fn exercise(port: bool, mode: i32, index: i32, case: i32) -> (Option<i32>, Vec<usize>, [usize; 2]) {
    let a = Rc::new(Item(11));
    let b = Rc::new(Item(11));
    let store = Store {
        events: Rc::new(RefCell::new(vec![a.clone(), b.clone(), a.clone()])),
        grid: RefCell::new(Grid {
            list: vec![b.clone(), a.clone()],
            by_key: HashMap::from([((7, 1), a.clone()), ((1, 7), b.clone())]),
            by_name: HashMap::from([(TEXT.to_owned(), Pair(a.clone(), a.clone()))]),
        }),
    };
    let reads = (case == 1).then(|| (store.events.borrow(), store.grid.borrow()));
    let events = (case == 2).then(|| store.events.borrow_mut());
    let grid = (case == 3).then(|| store.grid.borrow_mut());
    let op = [0, 0, 0, 1, 2, 3, 4, 0, 0][mode as usize];
    let mut probe = Probe {
        store: &store,
        loan: None,
        result: vec![],
        phase: 0,
        op,
    };
    let status = if port {
        let out = unsafe { query(&raw mut probe as u64, mode, index, index as u64) };
        let ok = unsafe { blood_last_trap_code() } == 0;
        assert!(probe.loan.is_none());
        if mode == 1 && index < 0 {
            assert_eq!(probe.phase, 0);
        } else if ok {
            assert_eq!(probe.phase, if out == 0 { 2 } else { 3 });
        }
        ok.then_some(out)
    } else {
        catch_unwind(AssertUnwindSafe(|| {
            let i = index as usize;
            match mode {
                0 => probe.result.extend(event(&store, i)),
                1 => probe.result.extend(signed(&store, index)),
                2 => probe.result.extend(forward(&store, i)),
                3 => probe.result.extend(list(&store, i)),
                4 => probe.result.extend(key(&store, index, 7)),
                5 => {
                    if let Some(Pair(a, b)) = name(&store, if index == 1 { TEXT } else { "" }) {
                        probe.result.extend([a, b]);
                    }
                }
                6 => probe.result.extend(find(&store, index)),
                7 | 8 => probe.result.extend(indexed(&store, i, 1u8)),
                _ => unreachable!(),
            }
            probe.result.first().map_or(0, |item| item.0)
        }))
        .ok()
    };
    drop((events, grid, reads));
    store.grid.borrow_mut().list.clear();
    store.events.borrow_mut().clear();
    let ids = probe
        .result
        .iter()
        .map(|v| {
            assert!(Rc::ptr_eq(v, &a) || Rc::ptr_eq(v, &b));
            usize::from(Rc::ptr_eq(v, &b))
        })
        .collect();
    (status, ids, [Rc::strong_count(&a), Rc::strong_count(&b)])
}

fn main() {
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..9 {
        for index in [i32::MIN, -1, 0, 1, 2, 3, 42, i32::MAX] {
            for case in 0..4 {
                assert_eq!(
                    exercise(false, mode, index, case),
                    exercise(true, mode, index, case)
                );
            }
        }
    }
    unsafe { blood_thread_leave() };
}

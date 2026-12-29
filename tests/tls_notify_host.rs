// Appended to test_thread_notification. The pointer snapshot is independent
// of the live key. Only the scope of emit owns the borrowed argument slots.
use std::panic::{AssertUnwindSafe, catch_unwind};

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn emit(mode: i32, arg: u64, text: u64) -> i32;
}

type Named = fn(&Item, &'static str);
enum Selected {
    One(Hook),
    Two(Named),
    Msg(Handler),
}

thread_local! {
    static SNAPSHOT: Cell<Option<Selected>> = const { Cell::new(None) };
    static ADDRESS: Cell<usize> = const { Cell::new(0) };
    static FAIL: Cell<bool> = const { Cell::new(false) };
    static LOG: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
    static READS: Cell<usize> = const { Cell::new(0) };
}

fn record(item: &Item, value: i32) {
    assert_eq!(ADDRESS.get(), std::ptr::from_ref(item) as usize);
    LOG.with_borrow_mut(|log| log.push(value));
    *item.borrow_mut() += value;
    assert!(!FAIL.get());
}
fn next(item: &Item) {
    record(item, 2);
}
fn first(item: &Item) {
    install(Some(next));
    record(item, 1);
    notify(item);
}
fn named(item: &Item, text: &'static str) {
    assert_eq!(text, "界\0β");
    TWO.set(None);
    record(item, 3);
}
fn receive(event: Event<'_>) {
    MSG.set(None);
    match event {
        Event::Item(item) => record(item, 4),
        Event::Other(text) => LOG.with_borrow_mut(|log| log.push(text.len() as i32)),
    }
}

#[unsafe(no_mangle)]
extern "C" fn select_callback(key: i32) -> u64 {
    READS.set(READS.get() + 1);
    catch_unwind(|| {
        let callback = match key {
            0 => ONE.with(Cell::get).map(Selected::One),
            1 => TWO.with(Cell::get).map(Selected::Two),
            2 => MSG.try_with(Cell::get).ok().flatten().map(Selected::Msg),
            3 => BAD.with(Cell::get).map(Selected::One),
            _ => unreachable!(),
        };
        let ticket = match callback {
            None => 0,
            Some(Selected::One(f)) if std::ptr::fn_addr_eq(f, next as Hook) => 2,
            Some(_) => 1,
        };
        assert!(SNAPSHOT.replace(callback).is_none());
        ticket
    })
    .unwrap_or(3)
}

#[unsafe(no_mangle)]
extern "C" fn deliver_callback(key: i32, ticket: u64, arg: u64, text: u64) -> i32 {
    i32::from(
        catch_unwind(|| {
            let event = if key == 2 {
                Some(
                    unsafe { &mut *(arg as *mut Option<Event<'_>>) }
                        .take()
                        .unwrap(),
                )
            } else {
                None
            };
            match (key, SNAPSHOT.take(), event) {
                (0, Some(Selected::One(f)), None) => {
                    let expected = if std::ptr::fn_addr_eq(f, next as Hook) {
                        2
                    } else {
                        1
                    };
                    assert_eq!(ticket, expected);
                    f(unsafe { &*(arg as *const Item) });
                }
                (1, Some(Selected::Two(f)), None) => {
                    assert_eq!(ticket, 1);
                    f(unsafe { &*(arg as *const Item) }, unsafe {
                        *(text as *const &'static str)
                    });
                }
                (2, Some(Selected::Msg(f)), Some(event)) => {
                    assert_eq!(ticket, 1);
                    f(event);
                }
                (2, None, Some(_)) => assert_eq!(ticket, 0),
                _ => unreachable!(),
            }
        })
        .is_ok(),
    )
}

#[derive(Debug, PartialEq)]
struct Outcome {
    trapped: [bool; 2],
    log: Vec<i32>,
    value: i32,
    installed: (bool, bool, bool),
}

fn run(port: bool, mode: i32, scenario: usize) -> Outcome {
    let item = Rc::new(RefCell::new(7));
    let alias = item.clone();
    ADDRESS.set(std::ptr::from_ref(&item) as usize);
    let present = scenario != 0;
    install(present.then_some(first));
    TWO.set(present.then_some(named));
    MSG.set(present.then_some(receive));
    READS.set(0);
    let mut trapped = [false; 2];
    for (step, failure) in trapped.iter_mut().enumerate() {
        let _shared = (step == 0 && scenario == 2).then(|| alias.borrow());
        let _exclusive = (step == 0 && scenario == 3).then(|| alias.borrow_mut());
        FAIL.set(step == 0 && scenario == 4);
        let text = "界\0β";
        let event = if scenario == 5 {
            Event::Other(text)
        } else {
            Event::Item(&item)
        };
        *failure = if port {
            let mut pending = Some(event);
            let by_value = matches!(mode, 6 | 7);
            let arg = if by_value {
                &raw mut pending as u64
            } else {
                &raw const item as u64
            };
            let code = unsafe { emit(mode, arg, &raw const text as u64) };
            assert_eq!(pending.is_none(), by_value);
            assert!(SNAPSHOT.take().is_none());
            let panic = unsafe { blood_last_trap_code() } != 0;
            if !panic {
                assert_eq!(code, 1);
            }
            panic
        } else {
            catch_unwind(AssertUnwindSafe(|| match mode {
                0 => notify(&item),
                1 | 2 => tagged(&item, 2u8),
                3 => relay(&item, 2),
                4 => outer(&item),
                5 => two(&item, text),
                6 => message(event),
                7 => bounce(event),
                8 => lazy(&item),
                9 => matched(&item),
                _ => unreachable!(),
            }))
            .is_err()
        };
    }
    assert_eq!(READS.get(), if port { 2 } else { 0 });
    assert_eq!(Rc::strong_count(&item), 2);
    Outcome {
        trapped,
        log: LOG.take(),
        value: *alias.borrow(),
        installed: (
            ONE.take().is_some(),
            TWO.take().is_some(),
            MSG.take().is_some(),
        ),
    }
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let text = info.to_string();
        if !text.contains("init") && !text.contains("borrowed") && !text.contains("!FAIL") {
            eprintln!("{info}");
        }
    }));
    unsafe { assert_eq!(blood_thread_enter(), 0) };
    for mode in 0..10 {
        for scenario in 0..6 {
            let expected = run(false, mode, scenario);
            assert_eq!(run(true, mode, scenario), expected, "{mode} {scenario}");
        }
    }
    unsafe { blood_thread_leave() };
}

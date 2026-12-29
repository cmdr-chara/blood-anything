// Appended to test_thread_callback_exchange. Each handle denotes one
// immutable pointer (or pair), even across repeated exchanges.
use std::panic::catch_unwind;
use std::sync::Barrier;

#[link(name = "owner", kind = "static")]
unsafe extern "C" {
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
    fn exchange(mode: i32, ticket: u64, fail: i32) -> u64;
}

fn observe(event: Event<'_>) -> usize {
    event.0.len() + 10 * encode(A.get()) as usize
}

fn inspect(event: Event<'_>) -> usize {
    event.0.len() + 100 * encode(B.get()) as usize
}

fn decode(ticket: u64) -> Slot {
    match ticket {
        0 => None,
        1 => Some(observe),
        2 => Some(inspect),
        _ => unreachable!(),
    }
}

fn encode(slot: Slot) -> u64 {
    match slot {
        None => 0,
        Some(f) if std::ptr::fn_addr_eq(f, observe as Hook) => 1,
        Some(f) if std::ptr::fn_addr_eq(f, inspect as Hook) => 2,
        _ => unreachable!(),
    }
}

fn hooks(ticket: u64) -> Option<Hooks> {
    decode(ticket).map(|pre| Hooks {
        pre,
        post: decode(3 - ticket).unwrap(),
    })
}

fn encode_pair(pair: Option<Hooks>) -> u64 {
    pair.map_or(0, |p| {
        assert_eq!(encode(Some(p.pre)) + encode(Some(p.post)), 3);
        encode(Some(p.pre))
    })
}

#[unsafe(no_mangle)]
extern "C" fn exchange_slot(key: i32, ticket: u64) -> u64 {
    catch_unwind(|| match key {
        0 => encode(A.with(|slot| slot.replace(decode(ticket)))),
        1 => encode(B.with(|slot| slot.replace(decode(ticket)))),
        2 => encode(BAD.with(|slot| slot.replace(decode(ticket)))),
        3 => encode_pair(BOTH.with(|slot| slot.replace(hooks(ticket)))),
        _ => unreachable!(),
    })
    .unwrap_or(3)
}

#[derive(Debug, PartialEq)]
struct Outcome {
    returned: Option<(u64, Option<usize>)>,
    state: [u64; 3],
}

fn run(port: bool, mode: i32, initial: u64, ticket: u64, fail: bool) -> Outcome {
    A.set(decode(initial));
    B.set(decode((initial + 1) % 3));
    BOTH.set(hooks(initial));
    let returned = if port {
        let previous = unsafe { exchange(mode, ticket, fail.into()) };
        (unsafe { blood_last_trap_code() } == 0).then_some(previous)
    } else {
        catch_unwind(|| {
            let input = decode(ticket);
            let previous = match mode {
                0 => encode(swap(input)),
                1 | 2 => encode(tagged(4u8, input)),
                3 => encode(relay(input, 4)),
                4 => encode(again(input)),
                5 => encode(second(input)),
                6 => encode(lazy(input)),
                7 => encode_pair(pair(hooks(ticket))),
                _ => unreachable!(),
            };
            assert!(!fail);
            previous
        })
        .ok()
    };
    // Invoke the returned callback after the exchange. Its reentrant
    // access must see the installed value on this thread.
    let returned = returned.map(|id| (id, decode(id).map(|f| f(Event("β\0")))));
    Outcome {
        returned,
        state: [encode(A.get()), encode(B.get()), encode_pair(BOTH.get())],
    }
}

fn worker(id: u64, barrier: &Barrier) {
    assert_eq!(unsafe { blood_thread_enter() }, 0);
    let old = unsafe { exchange(0, id, 0) };
    barrier.wait();
    assert_eq!(old, 0);
    assert_eq!(encode(A.get()), id);
    assert_eq!(unsafe { exchange(4, 0, 0) }, id);
    for mode in 0..8 {
        for initial in 0..3 {
            for ticket in 0..3 {
                for fail in [false, true] {
                    let expected = run(false, mode, initial, ticket, fail);
                    let actual = run(true, mode, initial, ticket, fail);
                    assert_eq!(actual, expected, "{mode} {initial} {ticket} {fail}");
                }
            }
        }
    }
    unsafe { blood_thread_leave() };
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        if !info.to_string().contains("initializing") && !info.to_string().contains("!fail") {
            eprintln!("{info}");
        }
    }));
    let barrier = Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| worker(1, &barrier));
        scope.spawn(|| worker(2, &barrier));
    });
}

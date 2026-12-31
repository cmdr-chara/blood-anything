use std::cell::Cell;
use std::fmt;

struct Value(u8);
macro_rules! formats {
    ($( $name:ident => $prefix:literal ),*) => {$(
        impl fmt::$name for Value {
            fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
                out.write_str(if self.0 == 0 { concat!($prefix, "a") } else { concat!($prefix, "b") })
            }
        }
    )*}
}
formats!(Display => "D", Debug => "Q", UpperExp => "E", LowerExp => "e", UpperHex => "X",
    LowerHex => "x", Octal => "o", Binary => "b", Pointer => "P");

struct Sink {
    trace: String,
    stop: usize,
    calls: usize,
}

impl fmt::Write for Sink {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.calls += 1;
        if self.calls == self.stop {
            return Err(fmt::Error);
        }
        self.trace.push_str(text);
        Ok(())
    }
}

fn main() {
    clones();
    for (n, sep, stop) in [
        (0, "δ", 0),
        (1, "-", 0),
        (3, "", 0),
        (3, "δ", 0),
        (3, "-", 1),
        (3, "-", 2),
        (3, "-", 3),
    ] {
        for style in [
            "Display",
            "Debug",
            "UpperExp",
            "LowerExp",
            "UpperHex",
            "LowerHex",
            "Octal",
            "Binary",
            "Pointer",
            "With",
            "WithDebug",
        ] {
            let polls = Cell::new(0);
            let mut cursor = 0..n;
            let it = std::iter::from_fn(|| {
                polls.set(polls.get() + 1);
                cursor.next().map(Value)
            });
            let mut sink = Sink {
                trace: String::new(),
                stop,
                calls: 0,
            };
            let result = if style.starts_with("With") {
                let mut count = 0;
                let wrapped = adapter::new_format(it, sep, |v, emit| {
                    count += 1;
                    emit(&v)?;
                    if count > 1 {
                        emit(&Value(0))?;
                    }
                    Ok(())
                });
                if style == "WithDebug" {
                    fmt::write(&mut sink, format_args!("{wrapped:?}"))
                } else {
                    fmt::write(&mut sink, format_args!("{wrapped}"))
                }
            } else {
                let wrapped = adapter::new_format_default(it, sep);
                macro_rules! output {
                    ($spec:literal) => {
                        fmt::write(&mut sink, format_args!($spec, wrapped))
                    };
                }
                match style {
                    "Display" => output!("{}"),
                    "Debug" => output!("{:?}"),
                    "UpperExp" => output!("{:E}"),
                    "LowerExp" => output!("{:e}"),
                    "UpperHex" => output!("{:X}"),
                    "LowerHex" => output!("{:x}"),
                    "Octal" => output!("{:o}"),
                    "Binary" => output!("{:b}"),
                    "Pointer" => output!("{:p}"),
                    _ => unreachable!(),
                }
            };
            println!(
                "{style}|{n}|{sep}|{stop}|{}|{}|{}|{}",
                polls.get(),
                sink.calls,
                result.is_ok(),
                sink.trace
            );
        }
    }
}

// A nontrivial Clone makes copying the original state by value observable.
struct State(Option<u64>);
impl Clone for State {
    fn clone(&self) -> Self {
        State(self.0.map(|x| x + 1))
    }
}
impl Iterator for State {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        self.0.take()
    }
}
fn clones() {
    let source = adapter::new_format_default(State(Some(4)), "·");
    let other = source.clone();
    let mut second = State(Some(9));
    let custom = adapter::new_format(State(Some(4)), "/", move |v, emit| {
        emit(&v)?;
        emit(&"|")?;
        emit(&second.next().unwrap())
    });
    let custom_copy = custom.clone();
    println!("{source}|{other}|{custom}|{custom_copy}");
    // Cloning a consumed formatter must not revive its iterator.
    let consumed = source.clone();
    let old = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| consumed.to_string())).is_err()
    );
    std::panic::set_hook(old);
}

use regex_automata::meta::BuildError;
use regex_syntax::Error;

pub fn convert(err: BuildError) -> String {
    if let Some(ref detail) = err.syntax_error() {
        detail.to_string()
    } else {
        err.to_string()
    }
}
pub fn plain(err: BuildError) -> String {
    err.to_string()
}
pub fn swapped(err: BuildError, other: BuildError) -> String {
    if let Some(ref detail) = err.syntax_error() {
        detail.to_string()
    } else {
        other.to_string()
    }
}
pub fn replacement(err: BuildError, other: Error) -> String {
    if let Some(ref _detail) = err.syntax_error() {
        other.to_string()
    } else {
        err.to_string()
    }
}
pub fn aliased(err: BuildError) -> String {
    if let Some(ref detail) = err.syntax_error() {
        let alias = detail;
        alias.to_string()
    } else {
        err.to_string()
    }
}
pub fn cloned(err: BuildError) -> String {
    if let Some(ref detail) = err.syntax_error() {
        (**detail).clone().to_string()
    } else {
        err.to_string()
    }
}
pub fn extra(err: BuildError) -> String {
    if let Some(ref detail) = err.syntax_error() {
        std::thread::yield_now();
        detail.to_string()
    } else {
        err.to_string()
    }
}
pub fn temp(err: BuildError) -> String {
    if let Some(ref detail) = err.clone().syntax_error() {
        detail.to_string()
    } else {
        err.to_string()
    }
}
pub fn wrong(err: BuildError) -> String {
    if let Some(ref _detail) = err.syntax_error() {
        err.to_string()
    } else {
        err.to_string()
    }
}
pub struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        panic!()
    }
}
pub fn destructor(err: BuildError) -> String {
    let _guard = Guard;
    if let Some(ref detail) = err.syntax_error() {
        detail.to_string()
    } else {
        err.to_string()
    }
}

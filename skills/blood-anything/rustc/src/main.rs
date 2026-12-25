#![feature(rustc_private)]

extern crate rustc_abi;
extern crate rustc_apfloat;
extern crate rustc_ast;
extern crate rustc_attr_ir;
extern crate rustc_driver;
extern crate rustc_hir as hir;
extern crate rustc_infer;
extern crate rustc_interface;
extern crate rustc_middle;
extern crate rustc_span;
extern crate rustc_trait_selection;

mod case_tables;
mod helpers;
mod lower;
mod program;
mod types;

use rustc_attr_ir::lang_items::LangItem;
use rustc_driver::{Callbacks, Compilation};
use rustc_interface::interface::Compiler;
use rustc_middle::ty::TyCtxt;
use std::{env, fs, process};

struct Translator {
    cargo: bool,
}

impl Callbacks for Translator {
    fn after_analysis<'tcx>(&mut self, _: &Compiler, tcx: TyCtxt<'tcx>) -> Compilation {
        let report = program::translate(tcx);
        fs::write(env::var_os("BA_REPORT").unwrap(), report.to_string())
            .expect("writing translation report");
        if self.cargo {
            Compilation::Continue
        } else {
            Compilation::Stop
        }
    }
}

fn main() -> process::ExitCode {
    let mut args: Vec<_> = env::args().collect();
    let cargo = env::var_os("BA_CARGO").is_some();
    if cargo {
        // Only cargo rustc's selected target receives the marker. Delegate probes,
        // build scripts and workspace dependencies to the original compiler.
        args.remove(0);
        let marker = env::var("BA_CARGO").unwrap();
        if !args.contains(&marker) {
            let status = process::Command::new(&args[0])
                .args(&args[1..])
                .status()
                .unwrap();
            process::exit(status.code().unwrap_or(1));
        }
        args.retain(|arg| arg != &marker);
    }
    args.push(format!("--sysroot={}", env::var("BA_SYSROOT").unwrap()));
    rustc_driver::catch_with_exit_code(|| {
        rustc_driver::run_compiler(&args, &mut Translator { cargo });
    })
}

#![feature(rustc_private)]

extern crate rustc_data_structures;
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
extern crate rustc_session;
extern crate rustc_trait_selection;

mod arena;
mod case_tables;
mod helpers;
mod lower;
mod program;
mod types;
mod workspace;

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
        let workspace = workspace::Workspace::load(tcx);
        let report = program::translate(tcx, workspace.as_ref());
        let path = workspace.map_or_else(
            || env::var_os("BA_REPORT").unwrap().into(),
            |workspace| workspace.report(),
        );
        fs::write(path, report.to_string()).expect("writing translation report");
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
        let selected = if env::var_os("BA_WORKSPACE").is_some() {
            // Cargo invokes the wrapper for build scripts and probes too.
            args.windows(2).any(|pair| {
                pair[0] == "--crate-type"
                    && (matches!(pair[1].as_str(), "lib" | "rlib" | "dylib" | "cdylib" | "staticlib")
                        || (pair[1] == "bin" && env::var_os("CARGO_BIN_NAME").is_some()))
            }) && env::var_os("CARGO_MANIFEST_DIR").is_some()
        } else {
            args.contains(&marker)
        };
        if !selected {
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

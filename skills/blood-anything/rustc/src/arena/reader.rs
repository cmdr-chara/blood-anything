//! Memory-backed readers. No file descriptors or external I/O callbacks.
use super::*;

pub(super) const READER: &str = "Read + Seek: memory cursor over bytes, IoSliceMut: slice loans";

impl Emitter<'_, '_> {
    pub(super) fn reader_call(&mut self, path: &str, args: &[String]) -> Option<String> {
        let tcx = self.tcx;
        if tcx.crate_name(self.id.krate).as_str() != "image" || {
            let path = tcx.def_path_str(self.id);
            !path.contains("hooks::GenericReader") && !path.ends_with("::read_exact_vec")
        } {
            return None;
        }
        let expr = match (path, args) {
            ("std::boxed::Box::<R>::new", [x])
                if tcx
                    .def_path_str(self.id)
                    .starts_with("hooks::GenericReader") =>
            {
                self.borrow_env(x)
            }
            ("std::io::BufReader::<std::boxed::Box<dyn hooks::ReadSeek>>::new", [x]) => x.clone(),
            (
                "<std::io::BufReader<std::boxed::Box<dyn hooks::ReadSeek>> as std::io::BufRead>::fill_buf",
                [x],
            ) => format!("baMirFillBuf(mut mem, {x})"),
            (
                "<std::io::BufReader<std::boxed::Box<dyn hooks::ReadSeek>> as std::io::Read>::read_vectored",
                [x, y],
            ) => format!("baMirReadVectored(mut mem, {x}, {y})"),
            ("std::vec::Vec::<u8>::len", [x]) => {
                format!("baMirScalar(mem.slots[baMirAddress({x})].count)")
            }
            ("std::vec::Vec::<u8>::try_reserve", [x, n]) => {
                format!("baMirReserveBytes(mut mem, {x}, {n}.lo)")
            }
            ("std::vec::Vec::<u8>::truncate", [x, n]) => {
                format!("baMirTruncate(mut mem, {x}, {n}.lo)")
            }
            ("<&mut R as std::io::Read>::take", [x, n]) => format!("baMirWords({x}.lo, {n}.lo)"),
            ("<std::io::Take<&mut R> as std::io::Read>::read_to_end", [x, y]) => {
                let take = self.bind(format!("mem.slots[baMirAddress({x})]"));
                format!("baMirReadToEnd(mut mem, {take}, {y})")
            }
            (
                "<std::result::Result<(), std::collections::TryReserveError> as std::ops::Try>::branch",
                [x],
            ) => format!("baMirBranchResult(mut mem, {x})"),
            (
                "<std::result::Result<(), std::io::Error> as std::ops::FromResidual<std::result::Result<!, std::collections::TryReserveError>>>::from_residual",
                [_],
            ) => {
                // Rust's From<TryReserveError> constructs ErrorKind::OutOfMemory.
                let kind = self.io_error_kind("OutOfMemory")?;
                format!("baMirRecord(mut mem, 1, [baMirScalar({kind}u64)])")
            }
            ("<std::io::ErrorKind as std::convert::Into<std::io::Error>>::into", [x]) => x.clone(),
            ("std::result::Result::<usize, std::io::Error>::err", [x]) => {
                format!("if {x}.lo == 1 {{ {x} }} else {{ baMirScalar(0) }}")
            }
            _ => return None,
        };
        self.f.layout.insert(READER);
        Some(expr)
    }

    fn io_error_kind(&self, name: &str) -> Option<u128> {
        for decl in &self.body.local_decls {
            let Some(adt) = decl.ty.ty_adt_def() else {
                continue;
            };
            if adt.is_enum() && self.tcx.def_path_str(adt.did()) == "std::io::ErrorKind" {
                let (index, _) = adt
                    .variants()
                    .iter_enumerated()
                    .find(|(_, v)| v.name.as_str() == name)?;
                return Some(adt.discriminant_for_variant(self.tcx, index).val);
            }
        }
        None
    }
}

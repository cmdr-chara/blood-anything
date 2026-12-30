//! A for loop over BufRead::lines reads one line per iteration, so an early
//! exit leaves the rest of the reader untouched, as in Rust.
use super::*;

// std::io::BufReader::read with its 8 KiB buffer: an empty buffer is skipped
// for outputs at least that large, and otherwise filled by a single read.
const BUFFERED_READ: &str = "fn baBufRead<R: BaTrait_std_io_Read>(mut reader: BaBufReader<R>, mut output: [u8]) -> std.Result<u64, BaIoError> {
    if reader.at == reader.held.len() {
        reader.at = 0
        reader.held.clear()
        if output.len() >= 8192 { return BaTrait_std_io_Read.read(mut reader.inner, mut output) }
        let fresh: Vec<u8> = Vec.filled(8192, 0u8)
        match BaTrait_std_io_Read.read(mut reader.inner, mut fresh) {
            .Ok(n) => {
                assert n <= 8192
                fresh.truncate(n)
                reader.held = move fresh
            }
            .Err(e) => { return .Err(e) }
        }
    }
    let left = reader.held.len() - reader.at
    let n = if output.len() < left { output.len() } else { left }
    for i in 0u64..n { output[i] = reader.held[reader.at + i] }
    reader.at += n
    .Ok(n)
}";

const READ_LINE: &str = "// One step of Rust's io::Lines. An invalid line is consumed before it fails.
pub fn baReadLine<R: BaTrait_std_io_BufRead>(mut reader: R) -> Option<std.Result<str, BaIoError>> {
    let bytes: Vec<u8> = []
    let done = false
    while !done {
        let used = 0u64
        let ready = true
        match BaTrait_std_io_BufRead.fill_buf(mut reader) {
            .Ok(view) => {
                if view.len() == 0 { done = true }
                while !done && used < view.len() {
                    bytes.push(view[used])
                    if view[used] == 10u8 { done = true }
                    used += 1
                }
            },
            .Err(error) => {
                if error.kind == .Interrupted { ready = false } else { return .Some(.Err(error.clone())) }
            }
        }
        if ready { BaTrait_std_io_BufRead.consume(mut reader, move used) }
    }
    if bytes.len() == 0 { return .None }
    let end = bytes.len()
    if bytes[end - 1] == 10u8 {
        end -= 1
        if end > 0 && bytes[end - 1] == 13u8 { end -= 1 }
    }
    match (try std.text.from_utf8_slice(bytes[..end])) {
        .Ok(line) => .Some(.Ok(line.clone())),
        .Err(_) => .Some(.Err(BaIoError { kind: .InvalidData, message: \"stream did not contain valid UTF-8\" }))
    }
}";

impl<'tcx> Lower<'_, 'tcx> {
    fn buffered_operation(&mut self, owner: DefId, name: &str) -> Result<(), String> {
        let tcx = self.tcx;
        let method = tcx
            .associated_items(owner)
            .in_definition_order()
            .find(|item| item.name().as_str() == name)
            .ok_or("buffered reader method")?
            .def_id;
        if self
            .operations
            .iter()
            .any(|op| op.owner == owner && op.method == method)
        {
            return Ok(());
        }
        let sig = tcx
            .fn_sig(method)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        let result = self.ty(sig.output())?;
        let declaration = match name {
            "fill_buf" => format!("fn fill_buf(mut arg0: Self) -> {result} from {{ arg0 }}"),
            _ => format!("fn consume(mut arg0: Self, move arg1: u64) -> {result}"),
        };
        self.operations.push(Operation {
            owner,
            method,
            name: name.into(),
            declaration,
            result,
            arg_count: sig.inputs().len(),
            fallible: false,
            error_value: false,
            constant: false,
            projection: None,
            method_types: Vec::new(),
            nested_witness: None,
            witness: None,
            byte_buffer_args: Vec::new(),
        });
        Ok(())
    }

    fn line_service(&mut self, source: crate::types::LineSource) {
        let (name, declaration) = source.service();
        self.program.types.io_error_used.set(true);
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .insert(name.into(), declaration.into());
        self.effects.needs.insert(name.into());
    }

    // The handles of std's own buffered readers. The provider keeps the
    // bytes that were read ahead, as std does for stdin.
    pub(super) fn line_reader_call(
        &mut self,
        e: &'tcx Expr<'tcx>,
        id: DefId,
        args: &[&'tcx Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        if !matches!(tcx.crate_name(id.krate).as_str(), "std" | "alloc" | "core") {
            return Ok(None);
        }
        let out = self.check.expr_ty(e);
        match (tcx.def_path_str(id).as_str(), args) {
            ("std::io::Stdin::lock", [input])
                if let E::Call(fun, []) = input.kind
                    && let ty::FnDef(stdin, _) = *self.check.expr_ty(fun).kind()
                    && tcx.def_path_str(stdin) == "std::io::stdin" =>
            {
                Ok(Some(format!("{} {{ held: true }}", self.ty(out)?)))
            }
            ("std::fs::File::open", [path]) => {
                self.ty(out)?;
                self.line_service(crate::types::LineSource::File);
                self.std_results.insert(e.hir_id);
                let mut lines = vec![];
                let bytes = self.file_path_bytes(path, &mut lines)?;
                lines.push(format!("BaFileLines.open({bytes})"));
                Ok(Some(block(&lines)))
            }
            (name, [inner])
                if name.starts_with("std::io::BufReader")
                    && name.ends_with("::new")
                    && crate::types::buffered_param(tcx, out).is_some()
                    && self.expr_local(inner).is_some() =>
            {
                let inner = self.expr(inner)?;
                Ok(Some(format!(
                    "{} {{ inner: move {inner}, held: [], at: 0u64 }}",
                    self.ty(out)?
                )))
            }
            ("std::io::Read::read", [reader, output])
                if let ty::Ref(_, target, hir::Mutability::Mut) =
                    *self.check.expr_ty_adjusted(reader).kind()
                    && let Some(inner) = crate::types::buffered_param(tcx, target) =>
            {
                let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = output.kind
                else {
                    return Err("buffered read output".into());
                };
                if self.expr_local(reader).is_none()
                    || !matches!(place.kind, E::Path(_) | E::Field(..))
                        && !self.direct_slice_place(place, true)
                {
                    return Err("buffered read output".into());
                }
                self.buffered_read(id, inner)?;
                let reader = self.expr(reader)?;
                let place = self.expr(place)?;
                self.std_results.insert(e.hir_id);
                Ok(Some(format!("baBufRead(mut {reader}, mut {place})")))
            }
            (name, [file])
                if name.starts_with("std::io::BufReader")
                    && name.ends_with("::new")
                    && crate::types::is_std_file(tcx, self.check.expr_ty(file)) =>
            {
                let file = self.expr(file)?;
                Ok(Some(format!("{} {{ id: ({file}).id }}", self.ty(out)?)))
            }
            _ => Ok(None),
        }
    }

    fn buffered_read(&mut self, method: DefId, inner: Ty<'tcx>) -> Result<(), String> {
        let owner = self
            .bound_trait(method, inner)
            .ok_or("buffered reader bound")?;
        self.ty(inner)?;
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .insert("baBufRead".into(), BUFFERED_READ.into());
        if !self
            .operations
            .iter()
            .any(|operation| operation.method == method)
        {
            self.operations.push(Operation {
                owner,
                method,
                name: "read".into(),
                declaration:
                    "fn read(mut arg0: Self, mut arg1: [u8]) -> std.Result<u64, BaIoError>".into(),
                result: "std.Result<u64, BaIoError>".into(),
                arg_count: 2,
                fallible: true,
                error_value: false,
                constant: false,
                projection: None,
                method_types: Vec::new(),
                nested_witness: None,
                witness: None,
                byte_buffer_args: Vec::new(),
            });
        }
        Ok(())
    }

    pub(super) fn reader_lines_loop(
        &mut self,
        head: &'tcx Expr<'tcx>,
        source: &'tcx Expr<'tcx>,
        item_pat: &'tcx Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let mut adapters = Vec::new();
        let mut current = source;
        let reader = loop {
            let E::MethodCall(_, inner, args, _) = current.kind else {
                return Ok(None);
            };
            match args {
                [] => break inner,
                [f] => {
                    let Some(name) = ["map", "filter", "filter_map"]
                        .into_iter()
                        .find(|name| self.iterator_method(current, name))
                    else {
                        return Ok(None);
                    };
                    adapters.push((name, f, current));
                    current = inner;
                }
                _ => return Ok(None),
            }
        };
        let Some(lines_method) = self.check.type_dependent_def_id(current.hir_id) else {
            return Ok(None);
        };
        let Some(owner) = tcx.trait_of_assoc(lines_method) else {
            return Ok(None);
        };
        if tcx.item_name(lines_method).as_str() != "lines"
            || tcx.def_path_str(owner) != "std::io::BufRead"
            || self.check.expr_ty(source) != self.check.expr_ty(head)
        {
            return Ok(None);
        }
        let ty::Ref(_, target, hir::Mutability::Mut) = *self.check.expr_ty(reader).kind() else {
            return Err("owned line reader".into());
        };
        let concrete = crate::types::line_source(tcx, target);
        if concrete.is_none() && !matches!(target.kind(), ty::Param(_)) {
            return Err("line reader type".into());
        }
        // The helper runs the provided methods. A local reader may replace them.
        let replaced = tcx
            .all_impls(owner)
            .filter(|imp| imp.is_local())
            .any(|imp| {
                tcx.associated_items(imp).in_definition_order().any(|item| {
                    matches!(item.name().as_str(), "lines" | "read_line" | "read_until")
                })
            });
        if replaced {
            return Err("replaced line reader method".into());
        }
        self.program.types.io_error_used.set(true);
        if let Some(source) = concrete {
            self.ty(target)?;
            self.line_service(source);
        } else {
            self.buffered_operation(owner, "consume")?;
            self.buffered_operation(owner, "fill_buf")?;
            self.program
                .types
                .witness_declarations
                .borrow_mut()
                .insert("baReadLine".into(), READ_LINE.into());
        }
        let mut setup = Vec::new();
        let place = self
            .exclusive_place(reader, &mut setup)?
            .ok_or("line reader place")?;
        if let Some(index) = self.origin(reader) {
            self.effects.mutable.insert(index);
        }

        let suffix = head.hir_id.local_id.as_u32();
        let mut item = self.unique_local(format!("baLine{suffix}"));
        let first = item.clone();
        let mut wrappers: Vec<(Vec<String>, String, String)> = Vec::new();
        for (index, (name, f, call)) in adapters.into_iter().rev().enumerate() {
            let next = self.unique_local(format!("baLine{suffix}x{index}"));
            let mut lines = Vec::new();
            match name {
                "filter" => {
                    let test = self.iterator_callback(f, &[&item], &mut lines)?;
                    wrappers.push((lines, format!("if {test} "), String::new()));
                }
                "filter_map" => {
                    let ok = matches!(*self.check.expr_ty(f).kind(), ty::FnDef(id, _)
                    if tcx.crate_name(id.krate).as_str() == "core"
                        && tcx.item_name(id).as_str() == "ok"
                        && tcx.impl_of_assoc(id).is_some_and(|imp| {
                            result_parts(tcx, tcx.type_of(imp).skip_binder()).is_some()
                        }));
                    if ok {
                        wrappers.push((
                            lines,
                            format!("match move {item} {{ .Err(_) => (), .Ok({next}) => "),
                            " }".into(),
                        ));
                    } else {
                        let found = self.iterator_callback(f, &[&item], &mut lines)?;
                        wrappers.push((
                            lines,
                            format!("match move {found} {{ .None => (), .Some({next}) => "),
                            " }".into(),
                        ));
                    }
                    item = next;
                }
                _ => {
                    let mapped = self.lines_map(f, call, &item, &mut lines)?;
                    lines.push(format!("let {next} = {mapped}"));
                    wrappers.push((lines, String::new(), String::new()));
                    item = next;
                }
            }
        }
        let mut inner = Vec::new();
        self.bind_pattern(item_pat, &item, &mut inner)?;
        inner.push(self.loop_body(head.hir_id, false, body)?);
        let mut code = block(&inner);
        for (mut lines, before, after) in wrappers.into_iter().rev() {
            lines.push(format!("{before}{code}{after}"));
            code = block(&lines);
        }
        let next = match concrete {
            Some(crate::types::LineSource::Stdin) => "BaStdinLines.next_line()".to_owned(),
            Some(crate::types::LineSource::File) => format!("BaFileLines.next_line({place})"),
            None => format!("baReadLine(mut {place})"),
        };
        setup.push(format!(
            "while true {{ match move {next} {{ .None => break, .Some({first}) => {code} }} }}"
        ));
        Ok(Some(block(&setup)))
    }

    // PathBuf::from on an owned line keeps its bytes.
    fn lines_map(
        &mut self,
        f: &'tcx Expr<'tcx>,
        call: &'tcx Expr<'tcx>,
        item: &str,
        lines: &mut Vec<String>,
    ) -> Code {
        if let ty::FnDef(id, _) = *self.check.expr_ty(f).kind()
            && self
                .tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| self.tcx.is_diagnostic_item(sym::From, tr))
            && let sig = self.check.expr_ty(f).fn_sig(self.tcx).skip_binder()
            && sig
                .output()
                .ty_adt_def()
                .is_some_and(|def| crate::types::is_std_path_buf(self.tcx, def.did()))
            && sig.inputs()[0]
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::String))
            && self
                .tcx
                .sess
                .target
                .options
                .families
                .iter()
                .any(|family| family == "unix")
        {
            let bytes = self.unique_local(format!("baLineBytes{}", call.hir_id.local_id.as_u32()));
            lines.push(format!("let {bytes}: [u8] = {item}"));
            return Ok(format!(
                "{} {{ encoded: {bytes}.to_vec() }}",
                self.ty(sig.output())?
            ));
        }
        self.iterator_callback(f, &[item], lines)
    }
}

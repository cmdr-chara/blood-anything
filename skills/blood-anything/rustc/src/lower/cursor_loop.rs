use super::*;
use crate::program::cursor_loop::{Plan, Stream};

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn start_cursor(&mut self, local: &hir::LetStmt<'tcx>) -> Option<Vec<String>> {
        let f = &self.program.functions[&self.key];
        let Plan::Loops(streams) = f.cursor_loop.as_ref()? else {
            return None;
        };
        let PatKind::Binding(_, id, _, _) = local.pat.kind else {
            return None;
        };
        let stream = streams.iter().find(|s| s.binding == id)?;
        let name = self.local_name(id);
        let first = self.unique_local(format!("{name}First"));
        let start = Key::original(stream.start);
        self.calls.push(Call {
            target: start,
            handles_error: false,
            origins: vec![Some(0), Some(1)],
        });
        let constructor = &self.program.functions[&start].name;
        let engine = &f.params[0].0;
        let data = &f.params[1].0;
        let param = &stream.param;
        self.expr_substitutions
            .insert(stream.empty, format!("{first}.is_none()"));
        self.bindings.insert(id, first.clone());
        Some(vec![
            format!("let {name} = {constructor}<BaEngine, {param}>({engine}, {data})"),
            format!("let {first} = {}", self.advance_cursor(stream)),
        ])
    }

    fn advance_cursor(&mut self, stream: &Stream) -> String {
        let next = Key::original(stream.next);
        let name = self.local_name(stream.binding);
        let data = &self.program.functions[&self.key].params[1].0;
        self.calls.push(Call {
            target: next,
            handles_error: false,
            origins: vec![None, Some(1)],
        });
        format!(
            "{}<{}>(mut {name}.it, {data})",
            self.program.functions[&next].name, stream.param
        )
    }

    pub(super) fn cursor_for(
        &mut self,
        head: hir::HirId,
        source: hir::HirId,
        pat: &'tcx Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let f = &self.program.functions[&self.key];
        let Some(Plan::Loops(streams)) = &f.cursor_loop else {
            return Ok(None);
        };
        let Some(stream) = streams.iter().find(|s| s.source == source) else {
            return Ok(None);
        };
        let PatKind::Tuple([index, item], _) = pat.kind else {
            return Err("cursor pair".into());
        };
        let PatKind::Binding(hir::BindingMode::NONE, ix, _, None) = index.kind else {
            return Err("cursor index".into());
        };
        let PatKind::Binding(hir::BindingMode::NONE, value, _, None) = item.kind else {
            return Err("cursor item".into());
        };
        let first = self
            .bindings
            .get(&stream.binding)
            .ok_or("missing cursor peek")?
            .clone();
        let counter = self.unique_local(format!("{first}Index"));
        let current = self.unique_local(format!("{first}Item"));
        let raw = self.unique_local(format!("{first}Value"));
        let index = self.local_name(ix);
        let local = self.local_name(value);
        let next = self.advance_cursor(stream);
        // Text records returned by next carry a view. Ordinary record methods
        // take a snapshot, so only the text field needs a copy.
        let ty = self.check.pat_ty(item);
        let record = self.ty(ty)?;
        let value = if f.params[1].1 == "str" {
            let ty::Adt(def, args) = *ty.kind() else {
                return Err("cursor record".into());
            };
            let mut fields = vec![];
            for field in def.all_fields() {
                let name = ident(field.name);
                let access = format!("{raw}.{name}");
                let val = if crate::types::shared_str(field.ty(self.tcx, args).skip_normalization())
                {
                    format!("{access}.to_owned()")
                } else {
                    format!("move {access}")
                };
                fields.push(format!("{name}: {val}"));
            }
            format!("{record} {{ {} }}", fields.join(", "))
        } else {
            format!("move {raw}")
        };
        let body = self.loop_body(head, false, body)?;
        Ok(Some(block(&[
            format!("let {counter} = 0u64"),
            format!(
                "while true {}",
                block(&[
                    format!(
                        "let {current} = if {counter} == 0 {{ let saved = move {first}; {first} = .None; move saved }} else {{ {next} }}"
                    ),
                    format!(
                        "let {raw} = match move {current} {{ .Some(v) => move v, .None => break }}"
                    ),
                    format!("let {index} = {counter}"),
                    format!("{counter} += 1"),
                    format!("let {local}: {record} = {value}"),
                    body,
                ])
            ),
        ])))
    }

    pub(crate) fn cursor_forward(&mut self, id: DefId, limit: u128) -> Code {
        let caller = &self.program.functions[&self.key];
        let target = Key::original(id);
        let callee = &self.program.functions[&target];
        let args = caller
            .generics
            .iter()
            .map(|g| g.split(':').next().unwrap())
            .collect::<Vec<_>>()
            .join(", ");
        self.calls.push(Call {
            target,
            handles_error: false,
            origins: vec![Some(0), Some(1), None, Some(2)],
        });
        Ok(format!(
            "{{ {}<{args}>({}, {}, {limit}u64, move {}) }}",
            callee.name, caller.params[0].0, caller.params[1].0, caller.params[2].0
        ))
    }
}

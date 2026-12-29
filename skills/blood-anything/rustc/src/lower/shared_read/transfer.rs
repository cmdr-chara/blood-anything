//! A returned guard belongs to the caller. Its ticket denotes the actual
//! Ref or RefMut, scoped to the source receiver's host borrow. The provider
//! must drain live tickets if the surrounding call unwinds.
use super::*;

#[derive(PartialEq)]
pub(super) struct Guard {
    exclusive: bool,
    error: Option<DefId>,
}

// Check the declared lifetimes before type checking erases them. Apply
// this to each forwarding boundary as well as the accessor itself.
pub(super) fn tied(tcx: TyCtxt<'_>, body: &hir::Body<'_>) -> bool {
    let sig = tcx
        .fn_sig(body.id().hir_id.owner.def_id)
        .instantiate_identity()
        .skip_normalization()
        .skip_binder();
    let Some(&source) = sig.inputs().first() else {
        return false;
    };
    let ty::Ref(region, _, hir::Mutability::Not) = *source.kind() else {
        return false;
    };
    let output = result_parts(tcx, sig.output()).map_or(sig.output(), |(ok, _)| ok);
    matches!(region.kind(), ty::ReBound(..))
        && matches!(*output.kind(), ty::Adt(_, args)
            if args.first().and_then(|arg| arg.as_region()) == Some(region))
}

impl Guard {
    pub(super) fn local(exclusive: bool) -> Self {
        Self {
            exclusive,
            error: None,
        }
    }

    pub(super) fn prove<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        tail: &'tcx Expr<'tcx>,
    ) -> Option<(CellPath, Self)> {
        let tcx = types.tcx;
        let check = tcx.typeck_body(body.id());
        // SharedRead already proved that any unsizing here preserves
        // the pointee and metadata, modulo erased lifetimes.
        let method = check.type_dependent_def_id(tail.hir_id)?;
        let name = tcx.item_name(method);
        let exclusive = match name.as_str() {
            "borrow" | "try_borrow" => false,
            "borrow_mut" | "try_borrow_mut" => true,
            _ => return None,
        };
        // Verifies the inherent method on the diagnostic RefCell type,
        // including Rc dereferences and the receiver's exact field path.
        let (path, _) = CellPath::prove(types, body, tail, name.as_str())?;
        let error = if let Some((_, err)) = result_parts(tcx, check.expr_ty(tail)) {
            Some(err.ty_adt_def()?.did())
        } else {
            None
        };
        Some((path, Self { exclusive, error }))
    }

    fn suffix(&self, path: &CellPath) -> String {
        let mode = if self.exclusive { "Mut" } else { "Shared" };
        format!("CellGuard{mode}{}", path.name())
    }

    pub(super) fn output(&self, types: &Types<'_>, path: &CellPath) -> Code {
        let declare = |name: String| -> Code {
            let decl = format!("pub linear struct {name} {{ ticket: u64 }}");
            if types
                .witness_declarations
                .borrow_mut()
                .entry(name.clone())
                .or_insert_with(|| decl.clone())
                != &decl
            {
                return Err("conflicting RefCell guard type".into());
            }
            Ok(name)
        };
        let lease = declare(format!("Ba{}", self.suffix(path)))?;
        if let Some(id) = self.error {
            let error = declare(format!("BaCellConflict{}", identity(id)))?;
            return Ok(format!("std.Result<{lease}, {error}>"));
        }
        Ok(lease)
    }

    fn service(&self, lower: &mut Lower<'_, '_>, path: &CellPath) -> Code {
        let suffix = self.suffix(path);
        let lease = format!("Ba{suffix}");
        let (prefix, result) = if self.error.is_some() {
            ("Try", self.output(&lower.program.types, path)?)
        } else {
            ("Get", format!("Option<{lease}>"))
        };
        let service = format!("Ba{prefix}{suffix}");
        if lower.unique_local(service.clone()) != service {
            return Err("shadowed cell guard provider".into());
        }
        let field = path.describe(lower.tcx);
        let decl = format!(
            "pub service {service} {{
    // Hold the actual guard on {field} until release or host unwind.
    fn acquire(token: u64) -> {result};
    fn release(move guard: {lease});
}}"
        );
        if lower
            .program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(service.clone())
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return Err("conflicting cell guard provider".into());
        }
        lower.effects.needs.insert(service.clone());
        Ok(service)
    }

    pub(super) fn acquire(
        &self,
        lower: &mut Lower<'_, '_>,
        path: &CellPath,
    ) -> Result<(String, String), String> {
        let service = self.service(lower, path)?;
        let token = &lower.program.functions[&lower.key].params[0].0;
        let acquire = format!("{service}.acquire({token}.token)");
        if self.error.is_some() {
            return Ok((service, format!("{{ move {acquire} }}")));
        }
        let guard = lower.unique_local("baGuard".into());
        let code = format!(
            "{{ match move {acquire} {{
    .None => {{ assert false }},
    .Some({guard}) => move {guard}
}} }}"
        );
        Ok((service, code))
    }
}

use super::*;
use crate::types::{is_duration, is_time_error};

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn clock_constructor(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        method: DefId,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let name = tcx.item_name(method);
        let (scale, nanos) = match name.as_str() {
            "from_secs" => (1u64, 0u32),
            "from_millis" => (1_000u64, 1_000_000u32),
            "from_micros" => (1_000_000u64, 1_000u32),
            "from_nanos" => (1_000_000_000u64, 1u32),
            _ => return Ok(None),
        };
        if method.is_local() || tcx.trait_of_assoc(method).is_some() {
            return Ok(None);
        }
        let Some(owner) = tcx
            .impl_of_assoc(method)
            .and_then(|imp| tcx.type_of(imp).skip_binder().ty_adt_def())
        else {
            return Ok(None);
        };
        if !is_duration(tcx, owner.did()) {
            return Ok(None);
        }
        let [value] = args else {
            return Ok(None);
        };
        if !matches!(self.check.expr_ty(value).kind(), ty::Uint(ty::UintTy::U64)) {
            return Ok(None);
        }
        if self.check.expr_ty(expr).ty_adt_def() != Some(owner) {
            return Ok(None);
        }
        let input = self.unique_local(format!("baDurationInput{}", expr.hir_id.local_id.as_u32()));
        Ok(Some(block(&[
            format!("let {input}: u64 = {}", self.expr(value)?),
            format!(
                "BaDuration {{ secs: {input} / {scale}u64, nanos: (({input} % {scale}u64).to_u32()) * {nanos}u32 }}"
            ),
        ])))
    }

    pub(super) fn clock_method(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        method: DefId,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let name = tcx.item_name(method);
        if method.is_local()
            || !matches!(
                name.as_str(),
                "duration_since"
                    | "duration"
                    | "as_secs"
                    | "subsec_nanos"
                    | "as_millis"
                    | "as_micros"
                    | "as_nanos"
            )
            || tcx.trait_of_assoc(method).is_some()
        {
            return Ok(None);
        }
        let Some(owner) = tcx
            .impl_of_assoc(method)
            .and_then(|imp| tcx.type_of(imp).skip_binder().ty_adt_def())
        else {
            return Ok(None);
        };
        let ty = self.check.expr_ty(receiver).peel_refs();
        if ty.ty_adt_def() != Some(owner) {
            return Ok(None);
        }
        // Only the actual std clock and epoch can be fused. Requiring direct
        // paths preserves evaluation of blocks that yield those values.
        if name.as_str() == "duration_since"
            && tcx.crate_name(method.krate).as_str() == "std"
            && tcx.def_path_str(owner.did()) == "std::time::SystemTime"
            && let E::Call(fun, []) = receiver.kind
            && let E::Path(ref path) = fun.kind
            && let Res::Def(DefKind::AssocFn, now) = self.check.qpath_res(path, fun.hir_id)
            && now.krate == method.krate
            && tcx.trait_of_assoc(now).is_none()
            && tcx.item_name(now).as_str() == "now"
            && tcx
                .impl_of_assoc(now)
                .is_some_and(|imp| tcx.type_of(imp).skip_binder().ty_adt_def() == Some(owner))
            && let [epoch] = args
            && let E::Path(ref path) = epoch.kind
            && let Res::Def(DefKind::Const, epoch) = self.check.qpath_res(path, epoch.hir_id)
            && epoch.krate == method.krate
            && tcx.def_path_str(epoch) == "std::time::UNIX_EPOCH"
        {
            let result = self.ty(self.check.expr_ty(expr))?;
            self.program.types.witness_declarations.borrow_mut().insert(
                "BaClock".into(),
                format!("pub service BaClock {{\n    fn since_unix_epoch() -> {result};\n}}"),
            );
            self.effects.needs.insert("BaClock".into());
            self.std_results.insert(expr.hir_id);
            return Ok(Some("BaClock.since_unix_epoch()".into()));
        }
        if !args.is_empty() {
            return Ok(None);
        }
        if is_time_error(tcx, owner.did()) && name.as_str() == "duration" {
            return Ok(Some(format!("({}).magnitude", self.expr(receiver)?)));
        }
        if !is_duration(tcx, owner.did()) {
            return Ok(None);
        }
        let scale = match name.as_str() {
            "as_secs" => return Ok(Some(format!("({}).secs", self.expr(receiver)?))),
            "subsec_nanos" => return Ok(Some(format!("({}).nanos", self.expr(receiver)?))),
            "as_millis" => 1_000,
            "as_micros" => 1_000_000,
            "as_nanos" => 1_000_000_000,
            _ => return Ok(None),
        };
        // A Duration can exceed u64 nanoseconds. Multiply two 32-bit
        // limbs separately so no intermediate overflows, then repack u128.
        let divisor = 1_000_000_000 / scale;
        let duration = self.unique_local("baDuration".into());
        let low = self.unique_local("baTimeLow".into());
        let high = self.unique_local("baTimeHigh".into());
        Ok(Some(block(&[
            format!("let {duration}: BaDuration = {}", self.expr(receiver)?),
            format!(
                "let {low}: u64 = ({duration}.secs & 4294967295u64) * {scale}u64 + {duration}.nanos.to_u64() / {divisor}u64"
            ),
            format!("let {high}: u64 = ({duration}.secs >> 32u64) * {scale}u64 + ({low} >> 32u64)"),
            format!(
                "(({low} & 4294967295u64) | (({high} & 4294967295u64) << 32u64), {high} >> 32u64)"
            ),
        ])))
    }
}

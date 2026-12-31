//! Infallible setup and bounded APP1/APP2 metadata operations of the
//! verified jpeg-encoder release. Keep the writer and the complete encoder
//! record available to subsequent calls lowered from dependency MIR.
use super::*;

const VERIFIED: &str = "BA_VERIFIED_JPEG_ENCODER";

fn operation(tcx: TyCtxt<'_>, id: DefId, receiver: Ty<'_>) -> bool {
    !id.is_local()
        && tcx.crate_name(id.krate).as_str() == "jpeg_encoder"
        && tcx.def_kind(id) == DefKind::AssocFn
        && tcx.trait_of_assoc(id).is_none()
        && tcx.visibility(id).is_public()
        && tcx.data_layout.pointer_size().bits() == 64
        && matches!(receiver.kind(), ty::Adt(def, args)
            if def.did().krate == id.krate && args.len() == 1
            && tcx.def_path_str(def.did()) == "jpeg_encoder::Encoder"
            && tcx.impl_of_assoc(id).is_some_and(|owner|
                tcx.type_of(owner).skip_binder().ty_adt_def() == Some(*def)))
        && verified_definition(
            tcx,
            id,
            VERIFIED,
            "md5=47a339cf5112aef82e5dcaa2f0959e9c",
            "sha256=2ba07ee29a53597e24b54f8401acaac497e0c8650ade1a51de16e210f087bd1b",
        )
}

// Read the four pairs of byte arrays from the audited release tree. This
// is a fixed data format, never a substitution of source text into Blood.
fn table_bytes(input: &str, name: &str, count: usize) -> Option<Vec<u8>> {
    let prefix = format!("static DEFAULT_{name}: [u8; {count}] = [");
    let (_, values) = input.split_once(&prefix)?;
    let (values, _) = values.split_once("];")?;
    let data: Vec<u8> = values
        .trim()
        .strip_suffix(',')?
        .split(',')
        .map(|s| u8::from_str_radix(s.trim().strip_prefix("0x")?, 16).ok())
        .collect::<Option<_>>()?;
    (data.len() == count).then_some(data)
}

fn constructor() -> Option<String> {
    let file = std::path::PathBuf::from(std::env::var_os(VERIFIED)?).with_file_name("huffman.rs");
    let data = std::fs::read_to_string(file).ok()?;
    let mut helper = include_str!("../helpers/jpeg_start.blood").to_owned();
    for kind in ["LUMA_DC", "LUMA_AC", "CHROMA_DC", "CHROMA_AC"] {
        let lengths = table_bytes(&data, &format!("{kind}_CODE_LENGTHS"), 16)?;
        let n = if kind.ends_with("DC") { 12 } else { 162 };
        let values = table_bytes(&data, &format!("{kind}_VALUES"), n)?;
        if lengths.iter().map(|&x| usize::from(x)).sum::<usize>() != n {
            return None;
        }
        helper = helper
            .replace(&format!("{kind}_LENGTHS"), &format!("{lengths:?}"))
            .replace(&format!("{kind}_VALUES"), &format!("{values:?}"));
    }
    Some(helper)
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn jpeg_constructor(
        &mut self,
        site: &'tcx Expr<'tcx>,
        fun: &'tcx Expr<'tcx>,
        arguments: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let [writer, quality] = arguments else {
            return Ok(None);
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return Ok(None);
        };
        let encoder = self.check.expr_ty(site);
        let ty::Adt(_, args) = *encoder.kind() else {
            return Ok(None);
        };
        if !matches!(fun.kind, E::Path(_))
            || !operation(self.tcx, id, encoder)
            || self.tcx.item_name(id).as_str() != "new"
            || self.parameter_index(writer).is_none()
            || !self.check.expr_adjustments(writer).is_empty()
            || !matches!(args.type_at(0).kind(), ty::Param(_))
            || self.check.expr_ty(writer) != args.type_at(0)
            || self.check.expr_ty(quality) != self.tcx.types.u8
            || self.parameter_index(quality).is_none()
            || !self.check.expr_adjustments(quality).is_empty()
            || self.program.types.is_partial_view(encoder)
        {
            return Ok(None);
        }
        let Some(decl) = constructor() else {
            return Ok(None);
        };
        self.ty(encoder)?;
        let stream = self.ty(args.type_at(0))?;
        let w = self.expr(writer)?;
        let q = self.expr(quality)?;
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .insert("baJpegStart".into(), decl);
        Ok(Some(format!("baJpegStart<{stream}>(move {w}, {q})")))
    }

    pub(super) fn jpeg_metadata(
        &mut self,
        site: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, place, [data], _) = site.kind else {
            return Ok(None);
        };
        let Some(id) = self.check.type_dependent_def_id(site.hir_id) else {
            return Ok(None);
        };
        let encoder = self.check.expr_ty(place);
        if !operation(self.tcx, id, encoder) || self.program.types.is_partial_view(encoder) {
            return Ok(None);
        }
        let icc = match self.tcx.item_name(id).as_str() {
            "add_icc_profile" => true,
            "add_exif_metadata" => false,
            _ => return Ok(None),
        };
        let ty::Adt(_, args) = *encoder.kind() else {
            return Ok(None);
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, bytes) = data.kind else {
            return Ok(None);
        };
        if !self.local_field_place(place)
            || !self.mutable_parameter_root(place)
            || !matches!(self.check.expr_adjustments(place), [a] if matches!(a.kind, Adjust::Borrow(_))
                && matches!(*a.target.kind(), ty::Ref(_, t, hir::Mutability::Mut) if t == encoder))
            || self.parameter_index(bytes).is_none()
            || !self.check.expr_adjustments(bytes).is_empty()
            || self.program.types.vec_element(self.check.expr_ty(bytes)) != Some(self.tcx.types.u8)
            || !matches!(self.check.expr_ty(bytes).kind(), ty::Adt(_, params)
                if self.program.types.global_allocator(params))
        {
            return Ok(None);
        }
        self.ty(self.check.expr_ty(site))?;
        let stream = self.ty(args.type_at(0))?;
        let place = self.expr(place)?;
        let bytes = self.expr(bytes)?;
        self.program.types.witness_declarations.borrow_mut().insert(
            "baJpegMetadata".into(),
            include_str!("../helpers/jpeg_metadata.blood").into(),
        );
        self.std_results.insert(site.hir_id);
        Ok(Some(format!(
            "baJpegMetadata<{stream}>(mut {place}, {bytes}[..], {icc})"
        )))
    }
}

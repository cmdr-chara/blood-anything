//! Non-owning EXR metadata and deterministic serial pixel enumeration.
use super::*;

impl<'tcx> Emitter<'_, 'tcx> {
    // typed.py checks the full extracted crate against its pinned archive.
    // Also check the definition belongs to this copy of the dependency.
    fn verified_crate(&self, id: DefId, key: &str) -> bool {
        let Some(root) = std::env::var_os(key) else {
            return false;
        };
        let file = self
            .tcx
            .sess
            .source_map()
            .lookup_source_file(self.tcx.def_span(id).lo());
        file.name.clone().into_local_path().is_some_and(|p| {
            std::path::Path::new(&root)
                .parent()
                .is_some_and(|dir| p.starts_with(dir))
        })
    }

    pub(super) fn pixels(
        &mut self,
        id: DefId,
        params: ty::GenericArgsRef<'tcx>,
        path: &str,
        method: &str,
        args: &[String],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        if tcx.crate_name(self.id.krate).as_str() != "image" {
            return Ok(None);
        }
        if path.starts_with("exr::") && self.verified_crate(id, "BA_VERIFIED_EXR") {
            return Ok(match (path, args) {
                ("exr::block::reader::Reader::<R>::meta_data", [x]) => Some(format!(
                    "baMirScalar(baMirField(mem.slots[baMirAddress({x})], 0))"
                )),
                ("exr::math::Vec2::<usize>::width", [x]) => {
                    Some(format!("mem.slots[baMirField({x}, 0)]"))
                }
                ("exr::math::Vec2::<usize>::height", [x]) => {
                    Some(format!("mem.slots[baMirField({x}, 1)]"))
                }
                _ => None,
            });
        }
        if path
            == "<exr::prelude::SmallVec<[exr::meta::header::Header; 3]> as std::ops::Index<usize>>::index"
            && let [x, i] = args
            && let Some(adt) = params.type_at(0).ty_adt_def()
            && self.verified_crate(adt.did(), "BA_VERIFIED_SMALLVEC")
        {
            self.f.layout.insert("SmallVec: contiguous header records");
            return Ok(Some(format!(
                "baMirScalar(baMirField(mem.slots[baMirAddress({x})], {i}.lo))"
            )));
        }
        if tcx.crate_name(id.krate).as_str() != "rayon"
            || !self.verified_crate(id, "BA_VERIFIED_RAYON")
        {
            return Ok(None);
        }
        let expr = match (method, args) {
            ("enumerate", [slice]) if path.starts_with("<rayon::slice::Iter") => slice.clone(),
            ("map", [slice, fun])
                if path.starts_with("<rayon::iter::Enumerate<rayon::slice::Iter") =>
            {
                let Some(closure_ty) = params.types().find(|t| matches!(t.kind(), ty::Closure(..)))
                else {
                    return Ok(None);
                };
                let ty::Closure(closure, _) = *closure_ty.kind() else {
                    return Ok(None);
                };
                if !closure.is_local()
                    || tcx.optimized_mir(closure).arg_count != 2
                    || !tcx.optimized_mir(closure).local_decls[mir::Local::from_usize(1)]
                        .ty
                        .is_ref()
                    || closure_ty.needs_drop(tcx, ty::TypingEnv::post_analysis(tcx, self.id))
                {
                    return Ok(None);
                }
                // The input is a slice of pixel places. Each mapped item
                // keeps its original place, including the mutable variant.
                let map = self.local(closure)?;
                let env = self.borrow_env(fun);
                let items = self.bind(format!("mem.slots[baMirAddress({slice})]"));
                let at = self.bind(format!("baMirAlloc(mut mem, {slice}.hi)"));
                let i = self.bind("0u64".into());
                self.lines.push(format!("while {i} < {slice}.hi {{"));
                let pair=self.bind(format!("baMirRecord(mut mem, 0, [baMirScalar({i}), baMirScalar(baMirField({items}, {i}))])"));
                let mapped = self.bind(format!("{map}(mut mem, cx, {env}, {pair})"));
                self.lines.push(format!("mem.slots[{at} + {i}] = {mapped}"));
                self.lines.push(format!("{i} += 1"));
                self.lines.push("}".into());
                format!("BaMirValue {{ lo: 0, hi: 0, first: {at}, count: {slice}.hi }}")
            }
            ("drive" | "drive_unindexed" | "with_producer", [mapped, consumer])
                if path
                    .starts_with("<rayon::iter::Map<rayon::iter::Enumerate<rayon::slice::Iter") =>
            {
                self.f
                    .layout
                    .insert("Rayon: serial collect (0), count (1), split and collect (2, index)");
                format!("baMirConsume(mut mem, {mapped}, {consumer})")
            }
            _ => return Ok(None),
        };
        Ok(Some(expr))
    }
}

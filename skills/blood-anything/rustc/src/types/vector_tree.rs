//! Blood 0.0.23 rejects cyclic generic declarations at native link time.
//! Keep each private recursive edge as a vector of preorder subtrees. A
//! record owns its payload and the size of its subtree (including itself).
//! Thus the first record identifies the whole prefix to move out, without
//! copying elements, introducing shared ownership or bounding tree depth.
use super::*;
use rustc_span::Symbol;

pub(crate) struct VectorTree {
    pub children: Symbol,
    payload: Symbol,
    pub pack: String,
    pub open: String,
}

impl<'tcx> Types<'tcx> {
    pub(crate) fn vector_tree(
        &self,
        id: DefId,
        mut unique: impl FnMut(String) -> String,
    ) -> Option<VectorTree> {
        let tcx = self.tcx;
        if !id.is_local()
            || tcx.def_kind(id) != hir::def::DefKind::Struct
            || tcx.visibility(id).is_public()
            || tcx.generics_of(id).count() != 1
        {
            return None;
        }
        let def = tcx.adt_def(id);
        let variant = def.non_enum_variant();
        if def.has_dtor(tcx) || variant.ctor.is_some() || variant.fields.len() != 2 {
            return None;
        }
        let declared = tcx.type_of(id).instantiate_identity().skip_normalization();
        // Match Rust field drop order with the traversal order of the records.
        let mut fields = variant.fields.iter();
        let payload = fields.next()?;
        let children = fields.next()?;
        let element = |field: &ty::FieldDef| {
            let ty = tcx
                .type_of(field.did)
                .instantiate_identity()
                .skip_normalization();
            let ty::Adt(vector, args) = ty.kind() else {
                return None;
            };
            if !tcx.is_diagnostic_item(sym::Vec, vector.did())
                || !self.global_allocator(args)
                || tcx.visibility(field.did).is_public()
            {
                return None;
            }
            Some(args.type_at(0))
        };
        if !matches!(element(payload)?.kind(), ty::Param(_)) || element(children)? != declared {
            return None;
        }
        Some(VectorTree {
            children: children.name,
            payload: payload.name,
            pack: unique("baPackSubtrees".into()),
            open: unique("baOpenSubtrees".into()),
        })
    }

    pub(crate) fn tree(&self, ty: Ty<'tcx>) -> Option<&VectorTree> {
        self.vector_trees.get(&ty.ty_adt_def()?.did())
    }
}

impl VectorTree {
    pub fn storage(element: &str) -> String {
        format!("Vec<Vec<(Vec<{element}>, u64)>>")
    }

    pub fn conversions(&self, name: &str) -> String {
        let Self {
            children,
            payload,
            pack,
            open,
        } = self;
        let children = ident(children);
        let payload = ident(payload);
        let storage = Self::storage("BaItem");
        format!(
            r#"priv fn {pack}<BaItem>(move nodes: Vec<{name}<BaItem>>) -> {storage} {{
    let forest: {storage} = []
    for node in move nodes {{
        let rows: Vec<(Vec<BaItem>, u64)> = []
        let size = 1u64
        for i in 0u64..node.{children}.len() {{ size += node.{children}[i].len() }}
        rows.push((node.{payload}, size))
        for subtree in move node.{children} {{ rows.append_move(move subtree) }}
        forest.push(move rows)
    }}
    forest
}}

priv fn {open}<BaItem>(mut forest: {storage}) -> Vec<{name}<BaItem>> {{
    let nodes: Vec<{name}<BaItem>> = []
    while !forest.is_empty() {{
        let rows = match (try forest.pop()) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}
        rows.reverse()
        let root = match (try rows.pop()) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}
        let children: {storage} = []
        while !rows.is_empty() {{
            let size = rows[rows.len() - 1].1
            let subtree: Vec<(Vec<BaItem>, u64)> = []
            for i in 0u64..size {{
                let row = match (try rows.pop()) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}
                subtree.push(move row)
            }}
            children.push(move subtree)
        }}
        nodes.push({name}<BaItem> {{ {payload}: root.0, {children}: children }})
    }}
    nodes.reverse()
    nodes
}}"#
        )
    }
}

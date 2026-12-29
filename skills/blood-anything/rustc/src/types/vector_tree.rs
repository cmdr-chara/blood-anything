//! Blood 0.0.23 rejects cyclic generic declarations at native link time.
//! Store recursive edges in field drop order. The length in each
//! record describes the entire subtree for a forest, or its first child
//! for a binary branch. Opening a branch moves its payloads in order.
use super::*;
use rustc_span::Symbol;

// Parallel vectors represent a private recursive map. Index zero is
// the root and each edge points at a distinct, later index.
#[derive(Clone, Copy)]
pub(crate) struct MapTree {
    pub edges: Symbol,
    pub payload: Symbol,
}

pub(crate) struct VectorTree {
    pub children: Symbol,
    payload: Symbol,
    pub pack: String,
    pub open: String,
}

// Two optional owned edges need only one length per record.
// An empty sequence is None, otherwise the root splits the remaining
// records into the two subtrees in declaration order.
pub(crate) struct BinaryTree {
    pub children: [Symbol; 2],
    payload: BinaryPayload,
    pub pack: String,
    pub open: String,
}

enum BinaryPayload {
    Leading(Symbol),
    Optional(Symbol),
    Pair {
        leading: bool,
        value: Symbol,
        metadata: Symbol,
        scalar: String,
    },
}

impl<'tcx> Types<'tcx> {
    fn tree_node(&self, id: DefId) -> Option<ty::AdtDef<'tcx>> {
        let tcx = self.tcx;
        if !id.is_local()
            || tcx.def_kind(id) != hir::def::DefKind::Struct
            || tcx.generics_of(id).count() != 1
        {
            return None;
        }
        let def = tcx.adt_def(id);
        (!def.has_dtor(tcx) && def.non_enum_variant().ctor.is_none()).then_some(def)
    }

    pub(crate) fn private_tree_node(&self, def: ty::AdtDef<'tcx>) -> bool {
        !self.tcx.visibility(def.did()).is_public()
            && def
                .non_enum_variant()
                .fields
                .iter()
                .all(|field| !self.tcx.visibility(field.did).is_public())
    }

    pub(crate) fn map_tree_args(&self, ty: Ty<'tcx>) -> Option<ty::GenericArgsRef<'tcx>> {
        if self.map_trees.is_empty() {
            return None;
        }
        let ty::Ref(_,inner,_) = *ty.kind() else { return None };
        let ty::Adt(def,args) = *inner.kind() else { return None };
        if !def.is_struct() || !def.did().is_local() {
            return None;
        }
        def.all_fields().find_map(|field| {
            let field = field.ty(self.tcx,args).skip_normalization();
            let ty::Adt(node,params) = *field.kind() else { return None };
            self.map_trees.contains_key(&node.did()).then_some(params)
        })
    }

    pub(crate) fn map_tree(&self, id: DefId) -> Option<MapTree> {
        let tcx = self.tcx;
        if !id.is_local() || tcx.def_kind(id) != hir::def::DefKind::Struct
            || tcx.generics_of(id).count() != 2
        {
            return None;
        }
        let def = tcx.adt_def(id);
        let fields = &def.non_enum_variant().fields;
        if !self.private_tree_node(def) || def.has_dtor(tcx)
            || fields.len() != 2 || def.non_enum_variant().ctor.is_some()
        {
            return None;
        }
        let node = tcx.type_of(id).instantiate_identity().skip_normalization();
        let mut edges = None;
        let mut payload = None;
        for field in fields {
            let ty = tcx.type_of(field.did).instantiate_identity().skip_normalization();
            if let ty::Adt(_, args) = *ty.kind()
                && self.hash_map(ty) && args.type_at(0).is_param(0)
                && args.type_at(1) == node
            {
                edges = Some(field.name);
            } else if self.option_payload(ty)?.is_param(1) {
                payload = Some(field.name);
            }
        }
        Some(MapTree { edges: edges?, payload: payload? })
    }

    pub(crate) fn binary_tree(
        &self,
        id: DefId,
        mut unique: impl FnMut(String) -> String,
    ) -> Option<BinaryTree> {
        let tcx = self.tcx;
        let def = self.tree_node(id)?;
        let declared = tcx.type_of(id).instantiate_identity().skip_normalization();
        let field_type = |field: &ty::FieldDef| {
            tcx.type_of(field.did)
                .instantiate_identity()
                .skip_normalization()
        };
        let fields = &def.non_enum_variant().fields;
        let (children, payload) = match fields.raw.as_slice() {
            [value, left, right]
                if self.private_tree_node(def)
                    && matches!(field_type(value).kind(), ty::Param(_)) =>
            {
                ([left, right], BinaryPayload::Leading(value.name))
            }
            [value, left, right]
                if fields
                    .iter()
                    .all(|field| !tcx.visibility(field.did).is_public())
                    && matches!(self.option_payload(field_type(value))?.kind(), ty::Param(_)) =>
            {
                ([left, right], BinaryPayload::Optional(value.name))
            }
            [value, metadata, left, right]
                if self.private_tree_node(def)
                    && matches!(field_type(value).kind(), ty::Param(_)) =>
            {
                let scalar = field_type(metadata);
                if !(scalar.is_integral() || scalar.is_bool() || scalar.is_char()) {
                    return None;
                }
                (
                    [left, right],
                    BinaryPayload::Pair {
                        leading: true,
                        value: value.name,
                        metadata: metadata.name,
                        scalar: self.blood(scalar).ok()?,
                    },
                )
            }
            [left, right, value, metadata] => {
                let ty::Adt(option, args) = field_type(value).kind() else {
                    return None;
                };
                let scalar = field_type(metadata);
                if !tcx.is_lang_item(option.did(), crate::LangItem::Option)
                    || !matches!(args.type_at(0).kind(), ty::Param(_))
                    || !(scalar.is_integral() || scalar.is_bool() || scalar.is_char())
                {
                    return None;
                }
                (
                    [left, right],
                    BinaryPayload::Pair {
                        leading: false,
                        value: value.name,
                        metadata: metadata.name,
                        scalar: self.blood(scalar).ok()?,
                    },
                )
            }
            _ => return None,
        };
        for field in children {
            let ty::Adt(option, args) = field_type(field).kind() else {
                return None;
            };
            if !tcx.is_lang_item(option.did(), crate::LangItem::Option)
                || self.boxed_value(args.type_at(0)) != Some(declared)
            {
                return None;
            }
        }
        let suffix = if matches!(payload, BinaryPayload::Optional(_)) {
            "Optional"
        } else {
            "Branch"
        };
        Some(BinaryTree {
            children: children.map(|field| field.name),
            pack: unique(format!("baPack{suffix}")),
            open: unique(format!("baOpen{suffix}")),
            payload,
        })
    }

    pub(crate) fn binary_edge(&self, node: Ty<'tcx>, field: Symbol) -> Option<&BinaryTree> {
        self.binary_trees
            .get(&node.ty_adt_def()?.did())
            .filter(|tree| tree.children.contains(&field))
    }

    pub(crate) fn vector_tree(
        &self,
        id: DefId,
        mut unique: impl FnMut(String) -> String,
    ) -> Option<VectorTree> {
        let tcx = self.tcx;
        let def = self.tree_node(id)?;
        if !self.private_tree_node(def) || def.non_enum_variant().fields.len() != 2 {
            return None;
        }
        let declared = tcx.type_of(id).instantiate_identity().skip_normalization();
        // Match Rust field drop order with the traversal order of the records.
        let mut fields = def.non_enum_variant().fields.iter();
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
            if !tcx.is_diagnostic_item(sym::Vec, vector.did()) || !self.global_allocator(args) {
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

impl BinaryTree {
    pub fn storage(&self, element: &str) -> String {
        match &self.payload {
            BinaryPayload::Leading(_) => format!("Vec<({element}, u64)>"),
            BinaryPayload::Optional(_) => format!("Vec<(Option<{element}>, u64)>"),
            BinaryPayload::Pair {
                scalar,
                leading: true,
                ..
            } => {
                format!("Vec<(({element}, {scalar}), u64)>")
            }
            BinaryPayload::Pair {
                scalar,
                leading: false,
                ..
            } => {
                format!("Vec<((Option<{element}>, {scalar}), u64)>")
            }
        }
    }

    pub fn conversions(&self, name: &str) -> String {
        let Self {
            children,
            payload,
            pack,
            open,
        } = self;
        let [left, right] = children.map(ident);
        let storage = self.storage("BaItem");
        let append = format!(
            "rows.append_move(move node.{left})\n        rows.append_move(move node.{right})"
        );
        // Trailing payloads follow both children in Rust's drop order.
        // Pop their root before reversing the descendants for the split.
        let pop = "let first = match (try rows.pop()) { .Ok(v) => v, .Err(_) => { assert false } }";
        let (write, read, init) = match payload {
            BinaryPayload::Leading(value) | BinaryPayload::Optional(value) => {
                let value = ident(value);
                (
                    format!("rows.push((node.{value}, size))\n        {append}"),
                    format!("rows.reverse()\n    {pop}"),
                    format!("{value}: first.0"),
                )
            }
            BinaryPayload::Pair {
                value,
                metadata,
                leading,
                ..
            } => {
                let value = ident(value);
                let metadata = ident(metadata);
                let push = format!("rows.push(((node.{value}, node.{metadata}), size))");
                let init = format!("{value}: first.0.0, {metadata}: first.0.1");
                if *leading {
                    (
                        format!("{push}\n        {append}"),
                        format!("rows.reverse()\n    {pop}"),
                        init,
                    )
                } else {
                    (
                        format!("{append}\n        {push}"),
                        format!("{pop}\n    rows.reverse()"),
                        init,
                    )
                }
            }
        };
        let branch = format!("Option<std.Box<{name}<BaItem>>>");
        format!(
            r#"priv fn {pack}<BaItem>(move root: {branch}) -> {storage} {{
    let rows: {storage} = []
    if root is .Some(boxed) {{
        let node = boxed.take()
        let size = node.{left}.len()
        {write}
    }}
    rows
}}

priv fn {open}<BaItem>(mut rows: {storage}) -> {branch} {{
    if rows.is_empty() {{ return .None }}
    {read}
    let left: {storage} = []
    for i in 0u64..first.1 {{
        let row = match (try rows.pop()) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}
        left.push(move row)
    }}
    rows.reverse()
    let right: {storage} = []
    right.append_move(move rows)
    rows = []
    {branch}.Some(std.Box.new({name}<BaItem> {{ {init}, {left}: left, {right}: right }}))
}}"#
        )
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

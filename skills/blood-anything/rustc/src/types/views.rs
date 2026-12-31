//! A partial struct is only a representation of a borrow. Keep it out of
//! Types::names, so owned types, constructors, returns and snapshots still
//! require the complete Rust representation.

mod cell_getter;
mod enums;
mod payload;
mod optional_rc;
mod rc_cell;
pub(crate) use rc_cell::{scalar_source, snapshot_literal};
mod rc_collection;
mod rc_loan;
pub(crate) use rc_loan::RcLoan;
mod summaries;
use summaries::Projection;

use super::{Code, Types, ident, type_param_name};
use crate::LangItem;
use hir::def_id::DefId;
use hir::{
    ExprKind as E, PatKind,
    def::{DefKind, Res},
    intravisit::Visitor,
};
use rustc_middle::ty::adjustment::{Adjust, DerefAdjustKind};
use rustc_middle::ty::{self, Ty, TypeVisitableExt};
use rustc_span::Symbol;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, BTreeMap, HashMap, HashSet};

pub const RC_IDENTITY: &str = "BaOpaqueRcIdentity";

// A method-generic predicate can only read the item for the duration of
// the call. No part of its environment may appear in the returned value.
pub(crate) fn cursor_predicate(tcx: ty::TyCtxt<'_>, method: DefId) -> bool {
    let Some(owner) = tcx.trait_of_assoc(method) else { return false };
    let Some(iterator) = tcx.lang_items().iterator_trait() else { return false };
    if !method.is_local() || !super::trait_includes(tcx, owner, iterator)
        || tcx.generics_of(owner).count() != 1 || tcx.generics_of(method).own_params.len() != 1
    {
        return false;
    }
    let sig = tcx.instantiate_bound_regions_with_erased(tcx.fn_sig(method).instantiate_identity().skip_normalization());
    let [receiver, predicate] = sig.inputs() else { return false };
    let Some(item) = tcx.get_diagnostic_item(rustc_span::sym::IteratorItem) else { return false };
    let projection = Ty::new_projection(tcx, ty::IsRigid::No, item, [tcx.types.self_param]);
    if sig.safety().is_unsafe()
        || !matches!(receiver.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if *inner == tcx.types.self_param)
        || !matches!(predicate.kind(), ty::Param(p) if p.index == 1)
        || !matches!(sig.output().kind(), ty::Adt(def, args)
            if tcx.is_lang_item(def.did(), LangItem::Option) && args.type_at(0) == projection)
    {
        return false;
    }
    let mut callable = false;
    let mut boolean = false;
    for (clause, _) in tcx.explicit_clauses_of(method).clauses {
        if let Some(bound) = clause.as_trait_clause() {
            let bound = bound.skip_binder();
            if tcx.is_lang_item(bound.def_id(), LangItem::Sized) { continue; }
            if bound.self_ty() != *predicate || !tcx.is_lang_item(bound.def_id(), LangItem::FnOnce)
                || !matches!(bound.trait_ref.args.type_at(1).kind(), ty::Tuple(inputs)
                    if matches!(inputs.as_slice(), [arg] if matches!(arg.kind(),
                        ty::Ref(region, value, hir::Mutability::Not) if region.is_bound() && *value == projection)))
            {
                return false;
            }
            callable = true;
        } else if let Some(bound) = clause.as_projection_clause() {
            let bound = bound.skip_binder();
            if !tcx.is_lang_item(tcx.parent(bound.def_id()), LangItem::FnOnce)
                || bound.projection_term.self_ty() != *predicate
                || bound.term.as_type() != Some(tcx.types.bool)
            {
                return false;
            }
            boolean = true;
        } else {
            return false;
        }
    }
    callable && boolean
}

pub struct CellSetter<'tcx> {
    pub cell: String,
    pub field: String,
    pub rhs: &'tcx hir::Expr<'tcx>,
}

pub struct View {
    pub(super) name: String,
    pub(super) declaration: String,
    params: Vec<usize>,
    // A nested view is still partial. Only a complete field ends the check.
    pub(crate) fields: HashMap<Symbol, Option<DefId>>,
    exclusive: Option<Symbol>,
    // Available only to checked field reads and writes. Never expose the RefCell
    // itself as a projected place or pass a guard across a call boundary.
    cells: HashMap<Symbol, DefId>,
    summaries: HashSet<Symbol>,
}

// Crate numbers are local to a rustc invocation. Resolve nested field types
// again in the consumer so re-exports use the right definition identities.
#[derive(Serialize, Deserialize)]
pub struct ExportedView {
    name: String,
    params: Vec<usize>,
    fields: BTreeMap<String, bool>,
    #[serde(default)]
    summaries: BTreeSet<String>,
}

impl View {
    pub fn export(&self, namespace: &str, emitted: &HashSet<&str>) -> Option<ExportedView> {
        emitted
            .contains(self.declaration.as_str())
            .then(|| ExportedView {
                name: format!("{namespace}.{}", self.name),
                params: self.params.clone(),
                summaries: self.summaries.iter().map(|field| field.to_string()).collect(),
                fields: self
                    .fields
                    .iter()
                    .map(|(name, child)| (name.to_string(), child.is_some()))
                    .collect(),
            })
    }

    pub fn import(tcx: ty::TyCtxt<'_>, id: DefId, view: ExportedView) -> Self {
        let mut fields = HashMap::new();
        for field in tcx.adt_def(id).all_fields() {
            let Some(&nested) = view.fields.get(field.name.as_str()) else {
                continue;
            };
            let child = if nested {
                let ty = tcx
                    .type_of(field.did)
                    .instantiate_identity()
                    .skip_normalization();
                // Resolve the same pointee used by the defining crate.
                let projected = match *ty.kind() {
                    ty::Ref(_, inner, hir::Mutability::Not) => inner,
                    ty::Adt(def, args)
                        if def.is_box()
                            || tcx.is_diagnostic_item(rustc_span::sym::Rc, def.did()) =>
                    {
                        args.type_at(0)
                    }
                    ty::Adt(def, args) if tcx.is_lang_item(def.did(), LangItem::Option) => {
                        args.type_at(0)
                    }
                    _ => ty,
                };
                let Some(def) = projected.ty_adt_def() else {
                    continue;
                };
                Some(def.did())
            } else {
                None
            };
            fields.insert(field.name, child);
        }
        Self {
            name: view.name,
            params: view.params,
            declaration: String::new(),
            fields,
            exclusive: None,
            cells: HashMap::new(),
            summaries: view.summaries.iter().map(|name| Symbol::intern(name)).collect(),
        }
    }
}

fn applied(name: &str, args: &[String]) -> String {
    if args.is_empty() {
        name.to_owned()
    } else {
        format!("{name}<{}>", args.join(", "))
    }
}

impl<'tcx> Types<'tcx> {
    pub fn prepare_views(
        &mut self,
        pruned: &[(DefId, String)],
        functions: &[DefId],
        mut unique: impl FnMut(String) -> String,
    ) {
        let mut pending = HashMap::new();
        for (id, name) in pruned {
            let def = self.tcx.adt_def(*id);
            if def.has_dtor(self.tcx)
                || self
                    .tcx
                    .generics_of(*id)
                    .own_params
                    .iter()
                    .any(|p| matches!(p.kind, ty::GenericParamDefKind::Const { .. }))
            {
                continue;
            }
            pending.insert(
                *id,
                unique(format!("{}View", name.trim_start_matches("r#"))),
            );
            // A complete type may contain an opaque RefCell. A projection
            // through Option or a shared loan can use just its inert fields.
            for field in def.all_fields() {
                let ty = self
                    .tcx
                    .type_of(field.did)
                    .instantiate_identity()
                    .skip_normalization();
                let candidate = match *ty.kind() {
                    ty::Ref(_, inner, hir::Mutability::Not) => Some(inner),
                    _ => self.option_payload(ty),
                };
                if let Some(payload) = candidate
                    && let ty::Adt(inner, args) = *payload.kind()
                    && inner.did().is_local()
                    && inner.is_struct()
                    && args.is_empty()
                    && !inner.has_dtor(self.tcx)
                    && let Some(name) = self.names.get(&inner.did())
                    && !self.cloneable_data(payload)
                {
                    pending.entry(inner.did()).or_insert_with(|| {
                        unique(format!("{}View", name.trim_start_matches("r#")))
                    });
                }
            }
        }
        let summaries: HashMap<_, _> = functions
            .iter()
            .filter_map(|id| {
                let body = self.tcx.hir_maybe_body_owned_by(id.as_local()?)?;
                let read = self.summary_getter(body)?;
                Some((read.field, read.projection))
            })
            .collect();
        let mut payloads = HashMap::<DefId, BTreeMap<String, String>>::new();
        for id in functions {
            if let Some(local) = id.as_local()
                && let Some(body) = self.tcx.hir_maybe_body_owned_by(local)
            {
                self.collect_rc_members(body, &mut payloads);
                if let Some(read) = self.payload_getter(body) {
                    payloads.entry(read.field)
                        .or_default()
                        .insert(read.name.to_string(), read.ty);
                }
            }
        }
        // A complete record can contain an opaque RefCell. Its value
        // representation cannot express an active borrow or its failure.
        // Also create a checked shared view for such getters and callers.
        let mut roots = Vec::new();
        for (&field, projection) in &summaries {
            if matches!(projection, Projection::Length | Projection::Tag) {
                continue;
            }
            let owner = self.tcx.parent(field);
            if self.tcx.generics_of(owner).count() != 0 || self.tcx.adt_def(owner).has_dtor(self.tcx) {
                continue;
            }
            roots.push(owner);
            if let Projection::Member(child, _) = *projection {
                roots.push(child);
            }
        }
        roots.sort_by_key(|id| id.index.as_u32());
        roots.dedup();
        for &id in &roots {
            if let Some(name) = self.names.get(&id) {
                pending.entry(id).or_insert_with(|| unique(format!("{}View", name.trim_start_matches("r#"))));
            }
        }
        // Removing a pending view breaks local cycles. External fields can
        // discover new candidates, so remember incomplete and rejected
        // definitions too. Each external struct is visited at most once.
        let mut discovered = HashSet::new();
        for id in pruned.iter().map(|&(id, _)| id).chain(roots) {
            self.prepare_view(id, &mut pending, &summaries, &payloads, &mut discovered);
        }
    }

    fn prepare_view(
        &mut self,
        id: DefId,
        pending: &mut HashMap<DefId, String>,
        requested: &HashMap<DefId, Projection>,
        payloads: &HashMap<DefId, BTreeMap<String, String>>,
        discovered: &mut HashSet<DefId>,
    ) {
        let Some(name) = pending.remove(&id) else {
            return;
        };
        let tcx = self.tcx;
        let env = ty::TypingEnv::post_analysis(tcx, id);
        let mut fields = HashMap::new();
        let mut used_params = HashSet::new();
        let mut rendered = Vec::new();
        let mut partial = false;
        let mut has_direct_field = false;
        let exclusive = self.exclusive_view_loan(id, env);
        for field in tcx.adt_def(id).all_fields() {
            let ty = match exclusive {
                Some((name, loan)) if name == field.name => loan,
                _ => tcx
                    .type_of(field.did)
                    .instantiate_identity()
                    .skip_normalization(),
            };
            // An array length may still name a const at this point. Use
            // the same rustc evaluation as the full declaration.
            if ty.has_aliases()
                && !matches!(*ty.kind(), ty::Array(element, len)
                    if !element.has_aliases() && super::array_len(tcx, len).is_some())
            {
                continue;
            }
            let optional = self.option_payload(ty);
            // Only expose the discriminant. Neither the pointee nor the
            // handle (including type parameters used solely by it) crosses.
            if optional.and_then(|inner| self.rc_target(inner)).is_some() {
                partial = true;
                rendered.push(format!("{}: Option<()>", ident(field.name)));
                fields.insert(field.name, None);
                continue;
            }
            let projected = self.partial_view_projection(ty);
            let nested = projected.ty_adt_def().map(|d| d.did());
            if let Some(child) = nested {
                if !child.is_local()
                    // A linked crate already selected its own fields. Rebuilding
                    // that view locally could change the ABI at a call site.
                    && !self.imported_crates.contains(&child.krate)
                    && discovered.insert(child)
                    && tcx.adt_def(child).is_struct()
                    && !tcx.adt_def(child).has_dtor(tcx)
                    && !self.tcx.generics_of(child).own_params.iter().any(|param| {
                        matches!(
                            param.kind,
                            ty::GenericParamDefKind::Type { .. }
                                | ty::GenericParamDefKind::Const { .. }
                        )
                    })
                    && !matches!(self.tcx.crate_name(child.krate).as_str(), "alloc" | "core" | "std")
                    && !pending.contains_key(&child)
                    && !self.views.contains_key(&child)
                    && !self.names.contains_key(&child)
                {
                    pending.insert(child, format!("{}View", self.external_name(child)));
                }
                self.prepare_view(child, pending, requested, payloads, discovered);
            }
            let nested = nested.filter(|child| {
                if optional.is_some() || ty.is_ref() {
                    self.views.get(child).is_some_and(|v| !v.fields.is_empty())
                } else {
                    self.views.contains_key(child) && !self.names.contains_key(child)
                }
            });
            let mapped = if let Some(child) = nested {
                partial = true;
                self.view_type(child, projected).ok().map(|name| {
                    if optional.is_some() {
                        format!("Option<{name}>")
                    } else {
                        name
                    }
                })
            } else if exclusive.is_some_and(|(name, _)| name == field.name) {
                partial = true;
                self.blood(ty.peel_refs()).ok()
            } else if self.shared_record_field(ty, env) {
                partial = true;
                self.blood(projected).ok()
            } else if self.view_field(ty, env) {
                self.blood(ty).ok()
            } else {
                None
            };
            if let Some(mapped) = mapped {
                // Optional projections and resolved array aliases must not
                // displace an existing cell-only getter snapshot.
                has_direct_field |= !ty.has_aliases() && (optional.is_none() || nested.is_none());
                rendered.push(format!("{}: {mapped}", ident(field.name)));
                fields.insert(field.name, nested);
                let mut record_params = |field: Ty<'tcx>| {
                    for part in field.walk().filter_map(|a| a.as_type()) {
                        if let ty::Param(param) = part.kind() {
                            used_params.insert(param.index);
                        }
                    }
                };
                if let (Some(child), ty::Adt(_, args)) = (nested, projected.kind()) {
                    for &index in &self.views[&child].params {
                        record_params(args.type_at(index));
                    }
                } else {
                    record_params(ty);
                }
            } else {
                // Even a Copy field can be opaque (e.g. fmt::Arguments).
                // Keep it in Rust. Uses rejects access to omitted fields
                // and whole-value operations through this borrow.
                partial = true;
            }
        }
        let mut cells = HashMap::new();
        if !has_direct_field {
            // A host taking this snapshot passes None when try_borrow fails.
            for field in tcx.adt_def(id).all_fields() {
                let ty = tcx
                    .type_of(field.did)
                    .instantiate_identity()
                    .skip_normalization();
                if let ty::Adt(cell, args) = *ty.kind()
                    && tcx.is_diagnostic_item(rustc_span::sym::RefCell, cell.did())
                    && let ty::Adt(inner, params) = *args.type_at(0).kind()
                    && params.is_empty()
                    && inner.did().is_local()
                    && (!self.names.contains_key(&inner.did())
                        || matches!(requested.get(&field.did), Some(Projection::Member(..))))
                {
                    self.prepare_view(inner.did(), pending, requested, payloads, discovered);
                    if let Some(state) = self.views.get(&inner.did())
                        && !state.fields.is_empty()
                    {
                        if cells.is_empty() {
                            fields.clear();
                            rendered.clear();
                            used_params.clear();
                        }
                        rendered.push(format!("{}: Option<{}>", ident(field.name), state.name));
                        cells.insert(field.name, inner.did());
                    }
                }
            }
        }
        // A summary is usable only by its checked getter. Exposing it as an
        // ordinary field would allow reading a length as the collection.
        let mut summaries = HashSet::new();
        if cells.is_empty() {
            for field in tcx.adt_def(id).all_fields() {
                if !self.names.contains_key(&id)
                    && let Some(slots) = payloads.get(&field.did)
                {
                    for (name, ty) in slots {
                        rendered.push(format!("{name}: {ty}"));
                        summaries.insert(Symbol::intern(name));
                    }
                }
                if fields.contains_key(&field.name) {
                    continue;
                }
                let ty = match requested.get(&field.did) {
                    Some(Projection::Length | Projection::Tag) if !self.names.contains_key(&id) => "u64".to_owned(),
                    Some(Projection::BorrowedLength) => "Option<u64>".to_owned(),
                    Some(Projection::Presence) => "Option<bool>".to_owned(),
                    Some(Projection::Member(child, _)) if has_direct_field => {
                        self.prepare_view(*child, pending, requested, payloads, discovered);
                        let Some(state) = self.views.get(child) else {
                            continue;
                        };
                        if state.fields.is_empty() {
                            continue;
                        }
                        format!("Option<{}>", state.name)
                    }
                    _ => continue,
                };
                rendered.push(format!("{}: {ty}", ident(field.name)));
                summaries.insert(field.name);
            }
        }
        if ((!partial && !requested.values().any(|p| matches!(p, Projection::Member(child, _) if *child == id))) || fields.is_empty()) && cells.is_empty() && summaries.is_empty() {
            return;
        }
        // A type argument used only behind an omitted field can itself be
        // unrepresentable, e.g. Cache<Arc<...>>.
        let (params, names): (Vec<_>, Vec<_>) = tcx
            .generics_of(id)
            .own_params
            .iter()
            .filter(|p| used_params.contains(&p.index))
            .map(|p| (p.index as usize, type_param_name(p.name, p.index)))
            .unzip();
        let declaration = format!(
            "pub struct {} {{ {} }}",
            applied(&name, &names),
            rendered.join(", ")
        );
        self.views.insert(
            id,
            View {
                name,
                params,
                declaration,
                fields,
                exclusive: exclusive.map(|(name, _)| name),
                cells,
                summaries,
            },
        );
    }

    // A single exclusive borrow plus separate state can cross a mutable
    // boundary as one record. Its owner supplies the referent in place,
    // so neither construction nor returning the record by value is valid.
    pub(crate) fn exclusive_view_field(&self, id: DefId) -> Option<Symbol> {
        self.views.get(&id)?.exclusive
    }

    pub(crate) fn exclusive_loan(&self, ty: Ty<'tcx>) -> Option<Symbol> {
        let id = ty.ty_adt_def()?.did();
        if self.names.contains_key(&id) {
            return None;
        }
        self.exclusive_view_field(id)
    }

    fn exclusive_view_loan(
        &self,
        id: DefId,
        env: ty::TypingEnv<'tcx>,
    ) -> Option<(Symbol, Ty<'tcx>)> {
        let tcx = self.tcx;
        let def = tcx.adt_def(id);
        if !id.is_local()
            || !def.is_struct()
            || def.has_dtor(tcx)
            || def.non_enum_variant().fields.len() < 2
        {
            return None;
        }
        // A parametric exclusive owner and its separate state are a
        // borrow-only input. Check every use of the loan below before the
        // ordinary trait lowerer can see the projected cursor value.
        if def.non_enum_variant().fields.len() == 2 {
            let mut fields = def.all_fields().map(|field| {
                let ty = tcx.type_of(field.did).instantiate_identity().skip_normalization();
                (field.name, ty)
            });
            let a = fields.next()?;
            let b = fields.next()?;
            for ((name, loan), (_, state)) in [(a, b), (b, a)] {
                if let ty::Ref(_, target, hir::Mutability::Mut) = *loan.kind()
                    && matches!(target.kind(), ty::Param(_))
                    && (state.is_integral() || matches!(state.kind(), ty::Param(_)) && state != target)
                {
                    return Some((name, loan));
                }
            }
        }
        let mut loan = None;
        for field in def.all_fields() {
            let ty = tcx
                .type_of(field.did)
                .instantiate_identity()
                .skip_normalization();
            if ty.is_bool() || ty.is_char() || ty.is_integral() {
                continue;
            }
            if loan.is_some() || !matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                return None;
            }
            // Resolve concrete associated types in the declaring environment.
            // The view and the use-site reborrow must agree on the referent.
            let ty = if ty.has_aliases() && !ty.has_non_region_param() {
                tcx.try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(ty))
                    .ok()?
            } else {
                ty
            };
            let ty::Ref(_, inner, hir::Mutability::Mut) = *ty.kind() else {
                return None;
            };
            let record = inner.ty_adt_def()?;
            if !record.is_struct()
                || record.has_dtor(tcx)
                || inner.has_aliases()
                || self.borrowed(inner)
            {
                return None;
            }
            if record.did().is_local() {
                self.names.get(&record.did())?;
            } else {
                // An external record has no local loan protocol. Only expose
                // a complete inert value for checked method reborrows.
                if inner.has_non_region_param()
                    || !inner.is_freeze(tcx, env)
                    || !self.snapshot_cloneable_data(inner)
                {
                    return None;
                }
                self.external_type(record.did()).ok()?;
                self.blood(inner).ok()?;
            }
            loan = Some((field.name, ty));
        }
        loan
    }

    pub(crate) fn option_payload(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = *ty.kind() else {
            return None;
        };
        self.tcx
            .is_lang_item(def.did(), LangItem::Option)
            .then(|| args.type_at(0))
    }

    pub fn is_option_method(&self, id: DefId) -> bool {
        let tcx = self.tcx;
        tcx.crate_name(id.krate).as_str() == "core"
            && tcx.trait_of_assoc(id).is_none()
            && tcx.impl_of_assoc(id).is_some_and(|imp| {
                self.option_payload(tcx.type_of(imp).instantiate_identity().skip_normalization())
                    .is_some()
            })
    }

    // Only the inherent Option::as_ref followed immediately by unwrap can
    // bind a payload view. Keep the same proof in the HIR scan and lowering.
    pub fn optional_projection(
        &self,
        check: &ty::TypeckResults<'tcx>,
        expr: &'tcx hir::Expr<'tcx>,
    ) -> Option<&'tcx hir::Expr<'tcx>> {
        let method = |call: &'tcx hir::Expr<'tcx>, name: &str| {
            let E::MethodCall(_, receiver, [], _) = call.kind else {
                return None;
            };
            let id = check.type_dependent_def_id(call.hir_id)?;
            (self.tcx.item_name(id).as_str() == name && self.is_option_method(id))
                .then_some(receiver)
        };
        let field = method(method(expr, "unwrap")?, "as_ref")?;
        let E::Field(base, key) = field.kind else {
            return None;
        };
        let owner = check.expr_ty_adjusted(base).peel_refs().ty_adt_def()?.did();
        if self.names.contains_key(&owner) {
            return None;
        }
        let child = self
            .views
            .get(&owner)?
            .fields
            .get(&key.name)
            .copied()
            .flatten()?;
        let payload = self.option_payload(check.expr_ty(field))?;
        (payload.ty_adt_def()?.did() == child).then_some(field)
    }

    // If the entire referent becomes representable, an outer partial
    // view can still project its fields. The host keeps the shared loan
    // while Blood reads a frozen record, without exposing the pointer.
    fn shared_record_field(&self, ty: Ty<'tcx>, env: ty::TypingEnv<'tcx>) -> bool {
        let ty::Ref(_, record, hir::Mutability::Not) = *ty.kind() else {
            return false;
        };
        record.ty_adt_def().is_some_and(|def| def.is_struct() && self.names.contains_key(&def.did()))
            && !record.has_non_region_param()
            && self.view_field(record, env)
            && self.snapshot_cloneable_data(record)
    }

    fn view_field(&self, ty: Ty<'tcx>, env: ty::TypingEnv<'tcx>) -> bool {
        // Freeze alone does not look through allocations, e.g. Vec<Cell<_>>.
        // Check the contents as well before exposing a field to shared aliases.
        !self.borrowed(ty)
            && self.cloneable_data(ty)
            && (ty.has_non_region_param() || ty.is_freeze(self.tcx, env))
    }

    fn view_type(&self, id: DefId, ty: Ty<'tcx>) -> Code {
        let ty::Adt(_, args) = ty.kind() else {
            return Err(format!("expected struct view for {ty}"));
        };
        // An owned table record can have no partial view at all when the
        // entries are its only field. Probing that optional ABI must be safe.
        let view = self.views.get(&id).ok_or_else(|| format!("unavailable struct view for {ty}"))?;
        let mut params = Vec::new();
        for &index in &view.params {
            let arg = args.type_at(index);
            if self.borrowed(arg)
                || (!matches!(arg.kind(), ty::Param(_)) && !self.cloneable_data(arg))
            {
                return Err(format!("unsupported view argument {arg}"));
            }
            params.push(self.blood(arg)?);
        }
        Ok(applied(&view.name, &params))
    }

    // At a host entry point the caller passes Some(state) iff try_borrow_mut
    // succeeds and writes back the projected fields before releasing the guard.
    // Require a pure scalar argument, so acquiring the guard cannot reorder
    // effects with either argument evaluation or destruction of the old value.
    pub fn cell_setter(&self, body: &'tcx hir::Body<'tcx>) -> Option<(String, CellSetter<'tcx>)> {
        let [owner, inputs @ ..] = body.params else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = owner.pat.kind else {
            return None;
        };
        let E::Block(block, _) = body.value.kind else {
            return None;
        };
        let assignment = match (block.stmts, block.expr) {
            ([], Some(expr)) => expr,
            ([stmt], None) => match stmt.kind {
                hir::StmtKind::Semi(expr) => expr,
                _ => return None,
            },
            _ => return None,
        };
        let E::Assign(place, rhs, _) = assignment.kind else {
            return None;
        };
        let E::Field(guard, field) = place.kind else {
            return None;
        };
        let check = self.tcx.typeck_body(body.id());
        if check.expr_ty(place) != check.expr_ty(rhs) {
            return None;
        }
        let mut source = rhs;
        loop {
            let ty = check.expr_ty(source);
            if !(ty.is_numeric() || ty.is_bool() || ty.is_char())
                || !check.expr_adjustments(source).is_empty()
            {
                return None;
            }
            match source.kind {
                E::Cast(inner, _) => source = inner,
                E::Unary(hir::UnOp::Neg, literal) if matches!(literal.kind, E::Lit(_)) => {
                    source = literal;
                }
                E::Lit(lit)
                    if inputs.is_empty() && snapshot_literal(self.tcx, ty, lit.node) =>
                {
                    break;
                }
                E::Path(_)
                    if matches!(inputs, [param]
                    if matches!(param.pat.kind, PatKind::Binding(hir::BindingMode::NONE, id, _, None)
                        if local_path(source, id))) =>
                {
                    break;
                }
                _ => return None,
            }
        }
        let (receiver, cell) = self.cell_guard(body, binding, guard, field.name, "borrow_mut")?;
        let target = check.expr_ty(receiver).peel_refs();
        let mapped = self.view_type(target.ty_adt_def()?.did(), target).ok()?;
        let setter = CellSetter {
            cell: ident(cell),
            field: ident(field),
            rhs,
        };
        Some((mapped, setter))
    }

    fn cell_guard(
        &self,
        body: &'tcx hir::Body<'tcx>,
        binding: hir::HirId,
        guard: &'tcx hir::Expr<'tcx>,
        field: Symbol,
        operation: &str,
    ) -> Option<(&'tcx hir::Expr<'tcx>, Symbol)> {
        let check = self.tcx.typeck_body(body.id());
        let E::MethodCall(_, receiver, [], _) = guard.kind else {
            return None;
        };
        // Accept an inline borrow or inspect the body of a local accessor.
        let (receiver, this, borrow, types) = if let E::Field(owner, _) = receiver.kind {
            (owner, binding, guard, check)
        } else {
            let id = check.type_dependent_def_id(guard.hir_id)?;
            if self.tcx.trait_of_assoc(id).is_some() {
                return None;
            }
            let accessor = self.tcx.hir_maybe_body_owned_by(id.as_local()?)?;
            let (this, borrow) = getter_tail(accessor)?;
            (receiver, this, borrow, self.tcx.typeck_body(accessor.id()))
        };
        let ty::Ref(_, target, hir::Mutability::Not) = *check.expr_ty(receiver).kind() else {
            return None;
        };
        let owner = target.ty_adt_def()?;
        let view = self.views.get(&owner.did())?;
        if view.cells.is_empty() || !local_path(receiver, binding) {
            return None;
        }
        let E::MethodCall(method, place, [], _) = borrow.kind else {
            return None;
        };
        let E::Field(base, cell) = place.kind else {
            return None;
        };
        let inner = *view.cells.get(&cell.name)?;
        let borrow_id = types.type_dependent_def_id(borrow.hir_id)?;
        if method.ident.name.as_str() != operation
            || !local_path(base, this)
            || self.tcx.trait_of_assoc(borrow_id).is_some()
            || !self.tcx.is_diagnostic_item(
                rustc_span::sym::RefCell,
                types.expr_ty(place).ty_adt_def()?.did(),
            )
            || types.expr_ty(base).peel_refs().ty_adt_def()?.did() != owner.did()
            || check
                .expr_ty_adjusted(guard)
                .peel_refs()
                .ty_adt_def()?
                .did()
                != inner
            || self.views.get(&inner)?.fields.get(&field) != Some(&None)
        {
            return None;
        }
        Some((receiver, cell.name))
    }

    pub(crate) fn rc_target(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = *ty.kind() else {
            return None;
        };
        (self.tcx.is_diagnostic_item(rustc_span::sym::Rc, def.did()) && self.global_allocator(args))
            .then(|| args.type_at(0))
    }

    // Identify Weak by the return ADT of Rc::downgrade, and require its
    // inherent upgrade. Callers also prove the adjustments to this receiver.
    pub(crate) fn weak_upgrade<'a>(
        &self,
        check: &ty::TypeckResults<'tcx>,
        call: &'a hir::Expr<'tcx>,
        rc: Ty<'tcx>,
    ) -> Option<(&'a hir::Expr<'tcx>, Ty<'tcx>)> {
        let tcx = self.tcx;
        let E::MethodCall(_, field, [], _) = call.kind else {
            return None;
        };
        let method = check.type_dependent_def_id(call.hir_id)?;
        if tcx.trait_of_assoc(method).is_some()
            || tcx.item_name(method).as_str() != "upgrade"
            || self.option_payload(check.expr_ty(call))? != rc
            || !check.expr_adjustments(call).is_empty()
        {
            return None;
        }
        let ty::Ref(_, weak, hir::Mutability::Not) = *check.expr_ty_adjusted(field).kind() else {
            return None;
        };
        let ty::Adt(def, _) = *weak.kind() else {
            return None;
        };
        if tcx
            .type_of(tcx.impl_of_assoc(method)?)
            .skip_binder()
            .ty_adt_def()?
            != def
            || self.weak_target(weak)? != self.rc_target(rc)?
        {
            return None;
        }
        Some((field, weak))
    }

    // The return type of the diagnostic Rc's inherent downgrade identifies
    // Weak even through reexports and aliases. A user allocator can have
    // observable destruction even when the pointer has no allocation.
    pub(crate) fn weak_target(&self, weak: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let tcx = self.tcx;
        let ty::Adt(def, args) = *weak.kind() else {
            return None;
        };
        let rc = tcx.get_diagnostic_item(rustc_span::sym::Rc)?;
        if def.did().krate != rc.krate || !self.global_allocator(args) {
            return None;
        }
        let downgrade = tcx
            .inherent_impls(rc)
            .iter()
            .flat_map(|&imp| tcx.associated_items(imp).in_definition_order())
            .map(|item| item.def_id)
            .find(|&id| {
                tcx.def_kind(id) == DefKind::AssocFn && tcx.item_name(id).as_str() == "downgrade"
            })?;
        let output = tcx
            .fn_sig(downgrade)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder()
            .output();
        (output.ty_adt_def()? == def).then(|| args.type_at(0))
    }

    fn rc_cell(&self, ty: Ty<'tcx>) -> bool {
        self.rc_target(ty)
            .and_then(|target| target.ty_adt_def())
            .is_some_and(|cell| {
                self.tcx
                    .is_diagnostic_item(rustc_span::sym::RefCell, cell.did())
            })
    }

    pub fn rc_identity_input(&self, ty: Ty<'tcx>) -> bool {
        let ty::Ref(_, inner, hir::Mutability::Not) = *ty.kind() else {
            return false;
        };
        if self.rc_cell(inner) {
            return true;
        }
        let ty::Adt(def, args) = *inner.kind() else {
            return false;
        };
        if !def.is_struct() {
            return false;
        }
        let [field] = def.non_enum_variant().fields.raw.as_slice() else {
            return false;
        };
        self.rc_cell(field.ty(self.tcx, args).skip_normalization())
    }

    // The input boundary assigns the same opaque token to aliases and distinct
    // tokens to distinct live allocations. Neither an address nor the contents
    // of the cell are available, even when the latter are mutably borrowed.
    fn rc_identity_binding(
        &self,
        check: &ty::TypeckResults<'tcx>,
        arg: &'tcx hir::Expr<'tcx>,
    ) -> Option<hir::HirId> {
        let ty = check.expr_ty(arg);
        if !self.rc_identity_input(ty)
            || self.tcx.erase_and_anonymize_regions(ty)
                != self
                    .tcx
                    .erase_and_anonymize_regions(check.expr_ty_adjusted(arg))
            || check.expr_adjustments(arg).iter().any(|a| {
                !matches!(
                    a.kind,
                    Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
                )
            })
        {
            return None;
        }
        let mut root = arg;
        if let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = arg.kind {
            root = place;
            if let E::Field(base, _) = place.kind {
                root = base;
            }
            // Field lookup may call a custom Deref, even when both wrappers
            // erase to the same token. Only peel built-in reference loads.
            if check
                .expr_adjustments(root)
                .iter()
                .any(|a| !matches!(a.kind, Adjust::Deref(DerefAdjustKind::Builtin)))
            {
                return None;
            }
            if let E::Unary(hir::UnOp::Deref, inner) = root.kind {
                if !check.expr_ty(inner).is_ref() || !check.expr_adjustments(inner).is_empty() {
                    return None;
                }
                root = inner;
            }
        }
        let E::Path(hir::QPath::Resolved(_, path)) = root.kind else {
            return None;
        };
        let Res::Local(binding) = path.res else {
            return None;
        };
        (self.rc_identity_input(check.expr_ty(root))
            && matches!(self.tcx.parent_hir_node(binding), hir::Node::Param(_))
            && self.tcx.hir_enclosing_body_owner(binding) == binding.owner.def_id)
            .then_some(binding)
    }

    // During signature collection the callee's Blood parameters may not be
    // available yet. Admit a single argument at a time, and check the emitted
    // parameter again at invocation. Never skip the other arguments' uses.
    fn local_call_input(
        &self,
        check: &ty::TypeckResults<'tcx>,
        arg: &'tcx hir::Expr<'tcx>,
    ) -> Option<(DefId, usize, Ty<'tcx>)> {
        if !matches!(arg.kind, E::Path(_) | E::AddrOf(..)) {
            return None;
        }
        let tcx = self.tcx;
        let hir::Node::Expr(call) = tcx.parent_hir_node(arg.hir_id) else {
            return None;
        };
        let (id, index) = match call.kind {
            E::Call(fun, args) => {
                let E::Path(ref path) = fun.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn | DefKind::AssocFn, id) =
                    check.qpath_res(path, fun.hir_id)
                else {
                    return None;
                };
                (id, args.iter().position(|a| a.hir_id == arg.hir_id)?)
            }
            E::MethodCall(_, receiver, args, _) => (
                check.type_dependent_def_id(call.hir_id)?,
                std::iter::once(receiver)
                    .chain(args)
                    .position(|a| a.hir_id == arg.hir_id)?,
            ),
            _ => return None,
        };
        if !id.is_local() || tcx.trait_of_assoc(id).is_some() {
            return None;
        }
        let input = *tcx
            .fn_sig(id)
            .instantiate_identity()
            .skip_binder()
            .inputs()
            .get(index)?;
        Some((id, index, input))
    }

    pub fn rc_identity_forward(
        &self,
        check: &ty::TypeckResults<'tcx>,
        arg: &'tcx hir::Expr<'tcx>,
    ) -> Option<(DefId, usize, hir::HirId)> {
        let (id, index, input) = self.local_call_input(check, arg)?;
        let tcx = self.tcx;
        let local = id.as_local()?;
        if !self.rc_identity_input(input) {
            return None;
        }
        let binding = self.rc_identity_binding(check, arg)?;
        let body = tcx.hir_maybe_body_owned_by(local)?;
        if tcx.hir_enclosing_body_owner(arg.hir_id) != binding.owner.def_id
            || self.rc_cell_read(body).is_some()
            || self.rc_collection(body).is_some()
        {
            return None;
        }
        Some((id, index, binding))
    }

    pub(crate) fn rc_inherent(
        &self,
        check: &ty::TypeckResults<'tcx>,
        fun: &'tcx hir::Expr<'tcx>,
        method: &str,
    ) -> Option<()> {
        let E::Path(ref path) = fun.kind else {
            return None;
        };
        let Res::Def(DefKind::AssocFn, id) = check.qpath_res(path, fun.hir_id) else {
            return None;
        };
        let tcx = self.tcx;
        if id.is_local() || tcx.item_name(id).as_str() != method || tcx.trait_of_assoc(id).is_some()
        {
            return None;
        }
        let owner = tcx
            .type_of(tcx.impl_of_assoc(id)?)
            .instantiate_identity()
            .skip_normalization();
        tcx.is_diagnostic_item(rustc_span::sym::Rc, owner.ty_adt_def()?.did())
            .then_some(())
    }

    // Casting between raw pointers preserves the data address, even when
    // it discards metadata. Only expose the final usize, never a pointer
    // that could be dereferenced or stored as an opaque token.
    pub fn rc_address(
        &self,
        check: &ty::TypeckResults<'tcx>,
        expr: &'tcx hir::Expr<'tcx>,
    ) -> Option<hir::HirId> {
        let handle = self.rc_address_handle(check, expr)?;
        let binding = self.rc_identity_binding(check, handle)?;
        // A captured token could outlive the allocation.
        (self.tcx.hir_enclosing_body_owner(expr.hir_id) == binding.owner.def_id).then_some(binding)
    }

    pub(crate) fn rc_address_handle(
        &self,
        check: &ty::TypeckResults<'tcx>,
        expr: &'tcx hir::Expr<'tcx>,
    ) -> Option<&'tcx hir::Expr<'tcx>> {
        let E::Cast(mut pointer, _) = expr.kind else {
            return None;
        };
        if check.expr_ty(expr) != self.tcx.types.usize {
            return None;
        }
        while check.expr_ty(pointer).is_raw_ptr() && check.expr_adjustments(pointer).is_empty() {
            match pointer.kind {
                E::Cast(inner, _) => pointer = inner,
                E::Call(fun, [handle]) => {
                    self.rc_inherent(check, fun, "as_ptr")?;
                    return Some(handle);
                }
                _ => break,
            }
        }
        None
    }

    pub fn rc_ptr_eq(
        &self,
        check: &ty::TypeckResults<'tcx>,
        expr: &'tcx hir::Expr<'tcx>,
    ) -> Option<[hir::HirId; 2]> {
        let E::Call(fun, [left, right]) = expr.kind else {
            return None;
        };
        self.rc_inherent(check, fun, "ptr_eq")?;
        Some([
            self.rc_identity_binding(check, left)?,
            self.rc_identity_binding(check, right)?,
        ])
    }

    // Both the use checker and lowering must agree on which projections
    // are transparent. In particular a user-defined as_ref may run code.
    pub fn rc_projection(
        &self,
        check: &ty::TypeckResults<'tcx>,
        expr: &'tcx hir::Expr<'tcx>,
    ) -> Option<&'tcx hir::Expr<'tcx>> {
        let (receiver, method) = match expr.kind {
            E::Unary(hir::UnOp::Deref, inner) => (inner, None),
            E::MethodCall(_, receiver, [], _) => {
                let id = check.type_dependent_def_id(expr.hir_id)?;
                (receiver, Some((id, check.node_args(expr.hir_id))))
            }
            E::Call(fun, [receiver]) => {
                let ty::FnDef(id, args) = *check.expr_ty(fun).kind() else {
                    return None;
                };
                // A block evaluating to the same FnDef may have effects.
                let E::Path(ref path) = fun.kind else {
                    return None;
                };
                if check.qpath_res(path, fun.hir_id) != Res::Def(DefKind::AssocFn, id) {
                    return None;
                }
                (receiver, Some((id, args.skip_binder())))
            }
            _ => return None,
        };
        let handle = check.expr_ty(receiver);
        let target = self.rc_target(handle.peel_refs())?;
        let output = check.expr_ty(expr);
        if let Some((id, args)) = method {
            let tr = self.tcx.trait_of_assoc(id)?;
            if !(self.tcx.is_diagnostic_item(rustc_span::sym::AsRef, tr)
                || self.tcx.lang_items().deref_trait() == Some(tr))
                || args.type_at(0) != handle.peel_refs()
                || !matches!(*output.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner == target)
            {
                return None;
            }
        } else if output != target && output != handle.peel_refs() {
            return None;
        }
        // Only a fixed shared binding, or its built-in dereference, can
        // carry the erased input. Never bypass an owned Rc expression.
        let binding = match receiver.kind {
            E::Unary(hir::UnOp::Deref, inner) => inner,
            _ => receiver,
        };
        if let E::Path(hir::QPath::Resolved(_, path)) = binding.kind
            && matches!(path.res, Res::Local(_))
            && let ty::Ref(_, rc, hir::Mutability::Not) = *check.expr_ty(binding).kind()
            && rc == handle.peel_refs()
        {
            return Some(binding);
        }
        None
    }

    pub fn rc_leaf_adjustment(&self, source: Ty<'tcx>, adjusted: Ty<'tcx>) -> bool {
        matches!((*source.kind(), *adjusted.kind()),
            (ty::Ref(_, rc, hir::Mutability::Not), ty::Ref(_, target, hir::Mutability::Not))
                if rc_leaf(target) && self.rc_target(rc) == Some(target))
    }

    fn borrowed_root(&self, ty: Ty<'tcx>) -> Option<DefId> {
        let ty::Ref(_, inner, mutability) = *ty.kind() else {
            return None;
        };
        let target = match self.rc_target(inner) {
            Some(_) if mutability.is_mut() => return None,
            // Scalars and text have no fields. Track the handle itself
            // until a checked projection reaches the immutable value.
            Some(target) if rc_leaf(target) => inner,
            Some(target) => target,
            None => inner,
        };
        Some(target.ty_adt_def()?.did())
    }

    pub fn is_partial_view(&self, ty: Ty<'tcx>) -> bool {
        ty.ty_adt_def().is_some_and(|def| {
            self.views.contains_key(&def.did()) && !self.names.contains_key(&def.did())
        })
    }

    // Only a direct, represented subobject can be projected by a getter.
    // Reject implicit conversions, custom derefs and pointer-backed fields.
    pub fn nested_view_getter(
        &self,
        body: &'tcx hir::Body<'tcx>,
        output: Ty<'tcx>,
    ) -> Option<(String, hir::HirId)> {
        let ty::Ref(_, payload, mutability) = *output.kind() else {
            return None;
        };
        if !self.is_partial_view(payload) {
            return None;
        }
        let (binding, tail) = getter_tail(body)?;
        let E::AddrOf(hir::BorrowKind::Ref, borrow, place) = tail.kind else {
            return None;
        };
        let E::Field(base, field) = place.kind else {
            return None;
        };
        let check = self.tcx.typeck_body(body.id());
        let ty::Ref(_, owner, _) = *check.expr_ty(base).kind() else {
            return None;
        };
        if borrow != mutability
            || !local_path(base, binding)
            || !self.is_partial_view(owner)
            || check.expr_ty_adjusted(base) != owner
            || check.expr_adjustments(tail).iter().any(|adj| {
                !matches!(
                    adj.kind,
                    Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
                )
            })
            || !check.expr_adjustments(place).is_empty()
            || self.tcx.erase_and_anonymize_regions(check.expr_ty(place))
                != self
                    .tcx
                    .erase_and_anonymize_regions(check.expr_ty_adjusted(tail).peel_refs())
        {
            return None;
        }
        let view = self.views.get(&owner.ty_adt_def()?.did())?;
        let nested = view.fields.get(&field.name)?;
        (*nested == Some(payload.ty_adt_def()?.did())).then(|| (ident(field), tail.hir_id))
    }

    pub(crate) fn cursor_view(&self, ty: Ty<'tcx>) -> Option<String> {
        let ty::Adt(def, args) = *ty.kind() else { return None };
        let view = self.views.get(&def.did())?;
        if let [loan] = view.params.as_slice() {
            let target = args.type_at(*loan);
            return Some(applied(&view.name, &[format!("[{}]", self.blood(target).ok()?)]));
        }
        let [loan, state] = view.params.as_slice() else { return None };
        let target = args.type_at(*loan);
        let data = args.type_at(*state);
        if !target.is_param(0) || !data.is_param(1) {
            return None;
        }
        Some(applied(&view.name, &[format!("[{}]", self.blood(target).ok()?), self.blood(data).ok()?]))
    }

    pub fn partial_view_type(&self, payload: Ty<'tcx>) -> Code {
        let def = payload.ty_adt_def().ok_or("expected a partial struct")?;
        self.view_type(def.did(), payload)
    }

    // A trait operation receives the partial input as a value snapshot. That
    // is exact for an immutable Rust borrow only when every represented field
    // is inert data: interior mutability or host-cell projections could make
    // the live referent diverge from the snapshot during the call.
    pub fn partial_view_snapshot_stable(
        &self,
        payload: Ty<'tcx>,
        env: ty::TypingEnv<'tcx>,
    ) -> bool {
        self.partial_view_snapshot_stable_at(payload, env, 0)
    }

    // The projection shape must mirror prepare_view: a nested view may be
    // reached through an immutable borrow, a unique Box, a shared handle, or
    // an Option payload. Treating the outer type as the child would either
    // reject valid inert projections or skip the child check entirely.
    fn partial_view_projection(&self, ty: Ty<'tcx>) -> Ty<'tcx> {
        let optional = self.option_payload(ty);
        match *ty.kind() {
            ty::Ref(_, inner, hir::Mutability::Not) => inner,
            ty::Adt(def, args)
                if def.is_box()
                    && self.global_allocator(args)
                    && self.boxed_value(ty).is_none() =>
            {
                args.type_at(0)
            }
            _ => self
                .rc_target(ty)
                .or_else(|| self.shared_handle_target(ty))
                .or(optional)
                .unwrap_or(ty),
        }
    }

    fn partial_view_snapshot_stable_at(
        &self,
        payload: Ty<'tcx>,
        env: ty::TypingEnv<'tcx>,
        depth: u32,
    ) -> bool {
        if depth > 64 {
            return false;
        }
        let Some(def) = payload.ty_adt_def() else {
            return false;
        };
        let Some(view) = self.views.get(&def.did()) else {
            return false;
        };
        if !view.cells.is_empty() || !view.summaries.is_empty() || !def.is_struct() {
            return false;
        }
        let ty::Adt(_, args) = payload.kind() else {
            return false;
        };
        def.non_enum_variant().fields.iter().all(|field| {
            let Some(nested) = view.fields.get(&field.name) else {
                return true;
            };
            let field_ty = self
                .tcx
                .type_of(field.did)
                .instantiate(self.tcx, args)
                .skip_normalization();
            if let Some(child) = nested {
                let projected = self.partial_view_projection(field_ty);
                projected
                    .ty_adt_def()
                    .is_some_and(|def| def.did() == *child)
                    && self.partial_view_snapshot_stable_at(projected, env, depth + 1)
            } else {
                self.snapshot_cloneable_data(field_ty) && field_ty.is_freeze(self.tcx, env)
            }
        })
    }

    // A borrowed Result slot must travel with the independent cursor on
    // mutable calls. Keep the ordinary read-only projection for shared calls.
    pub(crate) fn result_slot(&self, root: DefId, inner: Ty<'tcx>) -> Option<(Symbol, String)> {
        self.result_slot_with(root, inner, |state, _| self.blood(state))
    }

    pub(crate) fn result_slot_with(
        &self, root: DefId, inner: Ty<'tcx>, cursor_type: impl FnOnce(Ty<'tcx>, Ty<'tcx>) -> Code,
    ) -> Option<(Symbol, String)> {
        let tcx = self.tcx;
        let def = tcx.adt_def(root);
        if !root.is_local() || !def.is_struct() || def.has_dtor(tcx)
            || self.names.contains_key(&root) || def.non_enum_variant().fields.len() != 2
        {
            return None;
        }
        let mut fields = def.all_fields().map(|f| {
            (f.name, tcx.type_of(f.did).instantiate_identity().skip_normalization())
        });
        let a = fields.next()?;
        let b = fields.next()?;
        let ty::Adt(_, args) = inner.kind() else { return None };
        for ((slot, loan), (cursor, state)) in [(a, b), (b, a)] {
            if let ty::Ref(_, target, hir::Mutability::Mut) = *loan.kind()
                && let Some((ok, err)) = super::result_parts(tcx, target)
                && ok.is_unit()
                && let ty::Param(e) = err.kind()
                && let ty::Param(i) = state.kind()
                && i.index != e.index
                && self.views.get(&root)?.fields.contains_key(&cursor)
            {
                let name = format!("Ba{}Mut", self.views[&root].name);
                let state = args.type_at(i.index as usize);
                let error = args.type_at(e.index as usize);
                if self.borrowed(state) || self.borrowed(error)
                    || !(matches!(error.kind(), ty::Param(_))
                        || (error.is_primitive() && !super::wide_int(error)))
                {
                    return None;
                }
                let mapped = applied(&name, &[cursor_type(state, error).ok()?, self.blood(error).ok()?]);
                self.witness_declarations.borrow_mut().entry(name.clone()).or_insert_with(|| {
                    format!("pub struct {name}<I, E> {{ {}: I, {}: std.Result<(), E> }}",
                        ident(cursor), ident(slot))
                });
                return Some((slot, mapped));
            }
        }
        None
    }

    // Consuming a wrapper moves its exclusive result loan into a local.
    // Only the cursor may be polled, and the loan must only be written.
    pub(crate) fn result_reduction(
        &self, body: &'tcx hir::Body<'tcx>, owner: Ty<'tcx>,
    ) -> Option<(String, hir::HirId, hir::HirId)> {
        let tcx = self.tcx;
        let root = owner.ty_adt_def()?.did();
        let E::Block(block, None) = body.value.kind else { return None };
        let [stmt] = block.stmts else { return None };
        let hir::StmtKind::Let(local) = stmt.kind else { return None };
        let PatKind::Binding(hir::BindingMode::NONE, alias, _, None) = local.pat.kind else { return None };
        let PatKind::Binding(_, input, _, None) = body.params[0].pat.kind else { return None };
        let init = local.init?;
        let E::Field(base, field) = init.kind else { return None };
        let E::MethodCall(_, reduce, _, _) = block.expr?.kind else { return None };
        let E::MethodCall(_, cursor, [_, callback], _) = reduce.kind else { return None };
        let E::Field(place, other) = cursor.kind else { return None };
        let check = tcx.typeck_body(body.id());
        let method = check.type_dependent_def_id(reduce.hir_id)?;
        let tr = tcx.trait_of_assoc(method)?;
        let forward = tcx.lang_items().iterator_trait() == Some(tr)
            && tcx.item_name(method).as_str() == "try_fold";
        let reverse = tcx.crate_name(tr.krate).as_str() == "core"
            && tcx.item_name(tr).as_str() == "DoubleEndedIterator"
            && tcx.item_name(method).as_str() == "try_rfold";
        let E::Closure(closure) = callback.kind else { return None };
        if !(forward || reverse) || local.els.is_some()
            || !local_path(base, input) || !local_path(place, input)
            || !check.expr_adjustments(base).is_empty() || !check.expr_adjustments(place).is_empty()
            || check.pat_ty(local.pat) != check.expr_ty(init)
            || check.node_args(reduce.hir_id).type_at(0) != check.expr_ty(cursor)
        {
            return None;
        }
        // An owned cursor is consumed after the callback. Copy rules out
        // observable destruction when its storage remains in the caller.
        let state = check.expr_ty(cursor);
        let env = ty::TypingEnv::post_analysis(tcx, body.value.hir_id.owner.def_id);
        if !matches!(state.kind(), ty::Param(_))
            && (state.has_non_region_param() || !tcx.type_is_copy_modulo_regions(env, state)
                || crate::lower::iterator_method_overridden(tcx, env, method, state))
        {
            return None;
        }
        let (slot, mapped) = self.result_slot(root, owner)?;
        if field.name != slot || other.name == slot {
            return None;
        }
        struct Uses<'tcx> {
            tcx: ty::TyCtxt<'tcx>,
            input: hir::HirId,
            place: hir::HirId,
            alias: hir::HirId,
            callback: hir::def_id::LocalDefId,
            invalid: bool,
        }
        impl<'tcx> Visitor<'tcx> for Uses<'tcx> {
            fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
                if let E::Assign(lhs, rhs, _) = expr.kind
                    && let E::Unary(hir::UnOp::Deref, path) = lhs.kind
                    && local_path(path, self.alias)
                    && self.tcx.hir_parent_iter(path.hir_id).find_map(|(_, node)| {
                        if let hir::Node::Expr(e) = node && let E::Closure(c) = e.kind {
                            Some(c.def_id)
                        } else {
                            None
                        }
                    }) == Some(self.callback)
                {
                    self.visit_expr(rhs);
                    return;
                }
                self.invalid |= local_path(expr, self.alias)
                    || (local_path(expr, self.input) && expr.hir_id != self.place);
                if let E::Closure(c) = expr.kind {
                    self.visit_body(self.tcx.hir_body(c.body));
                } else {
                    hir::intravisit::walk_expr(self, expr);
                }
            }
        }
        let mut scan = Uses {
            tcx, input, place: place.hir_id, alias, callback: closure.def_id, invalid: false,
        };
        scan.visit_expr(block.expr?);
        (!scan.invalid).then_some((mapped, alias, reduce.hir_id))
    }

    // DebugStruct::field reads the referent immediately. The shared
    // reborrow cannot escape through the formatter.
    pub(crate) fn debug_struct_field(
        &self,
        check: &ty::TypeckResults<'tcx>,
        field: &hir::Expr<'tcx>,
    ) -> bool {
        let tcx = self.tcx;
        let hir::Node::Expr(parent) = tcx.parent_hir_node(field.hir_id) else { return false };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, _) = parent.kind else {
            return false;
        };
        let hir::Node::Expr(call) = tcx.parent_hir_node(parent.hir_id) else { return false };
        let E::MethodCall(_, builder, [_, value], _) = call.kind else { return false };
        let Some(method) = check.type_dependent_def_id(call.hir_id) else { return false };
        let Some(def) = check.expr_ty_adjusted(builder).peel_refs().ty_adt_def() else {
            return false;
        };
        value.hir_id == parent.hir_id
            && tcx.get_diagnostic_item(rustc_span::sym::Debug).is_some_and(|tr| method.krate == tr.krate)
            && tcx.trait_of_assoc(method).is_none()
            && tcx.item_name(method).as_str() == "field"
            && matches!(tcx.def_path_str(def.did()).as_str(),
                "core::fmt::DebugStruct" | "std::fmt::DebugStruct")
    }

    pub(crate) fn debug_impl(&self, id: DefId) -> bool {
        matches!(self.tcx.def_kind(id), DefKind::AssocFn)
            && self.tcx.impl_of_assoc(id)
                .and_then(|imp| self.tcx.impl_opt_trait_ref(imp))
                .is_some_and(|r| self.tcx.is_diagnostic_item(
                    rustc_span::sym::Debug,
                    r.instantiate_identity().skip_normalization().def_id,
                ))
    }

    fn derived_result_debug(&self, body: &'tcx hir::Body<'tcx>, inner: Ty<'tcx>) -> bool {
        let tcx = self.tcx;
        let Some(debug) = tcx.get_diagnostic_item(rustc_span::sym::Debug) else { return false };
        let id = body.value.hir_id.owner.def_id.to_def_id();
        let derived = |method| {
            matches!(tcx.def_kind(method), DefKind::AssocFn)
                && tcx.impl_of_assoc(method).is_some_and(|imp| {
                    tcx.is_automatically_derived(imp)
                        && tcx.impl_opt_trait_ref(imp).is_some_and(|r| {
                            let bound = r.instantiate_identity().skip_normalization();
                            bound.def_id == debug && bound.self_ty().ty_adt_def() == inner.ty_adt_def()
                                && self.automatic_impl(bound.self_ty(), debug, rustc_span::sym::Debug)
                        })
                })
        };
        if derived(id) {
            return true;
        }
        // A direct formatter forwarder must pass the same full view.
        let E::Block(block, None) = body.value.kind else { return false };
        let Some(call) = block.expr.filter(|_| block.stmts.is_empty()) else { return false };
        let E::Call(callee, [value, formatter]) = call.kind else { return false };
        let check = tcx.typeck_body(body.id());
        let ty::FnDef(method, args) = *check.expr_ty(callee).kind() else { return false };
        let env = ty::TypingEnv::post_analysis(tcx, id);
        let [input, output] = body.params else { return false };
        let PatKind::Binding(_, binding, _, None) = input.pat.kind else { return false };
        let PatKind::Binding(_, dest, _, None) = output.pat.kind else { return false };
        matches!(tcx.def_kind(method), DefKind::AssocFn)
            && tcx.trait_of_assoc(method) == Some(debug)
            && local_path(value, binding) && local_path(formatter, dest)
            && matches!(ty::Instance::try_resolve(tcx, env, method, args.skip_binder()),
                Ok(Some(instance)) if derived(instance.def_id()))
    }

    pub fn input_type(
        &self,
        body: &'tcx hir::Body<'tcx>,
        index: usize,
        ty: Ty<'tcx>,
        view_tail: Option<hir::HirId>,
    ) -> Code {
        let ty::Ref(_, inner, mutability) = *ty.kind() else {
            if self.rc_target(ty).is_some()
                && !(self.shared_handle_data(ty) && moves_into_record(body, index))
            {
                // Only a direct move into the result preserves the caller's
                // strong reference without requiring a decrement here.
                return Err("owned Rc input".into());
            }
            return self.signature_type(ty);
        };
        if mutability == hir::Mutability::Mut && self.shared_handle_target(inner).is_some() {
            return Err("mutable shared handle".into());
        }
        if let ty::Ref(_, _, hir::Mutability::Not) = *ty.kind()
            && let Some(def) = inner.ty_adt_def()
            && let Some(name) = self.enum_views.get(&def.did())
        {
            return self.enum_input(body, index, def, name);
        }
        if self.rc_collection(body).is_some() {
            return Ok("Option<u64>".into());
        }
        if let Some(read) = self.rc_cell_read(body) {
            let original = self.tcx.typeck_body(body.id()).expr_ty(read.receiver);
            if self.tcx.erase_and_anonymize_regions(original)
                != self.tcx.erase_and_anonymize_regions(ty)
            {
                return Err("specialized Rc cell snapshot".into());
            }
            return Ok(read.input);
        }
        if self.rc_identity_input(ty) {
            let generics = self.tcx.generics_of(body.value.hir_id.owner.def_id);
            if (0..generics.count())
                .any(|i| generics.param_at(i, self.tcx).name.as_str() == RC_IDENTITY)
            {
                return Err("shadowed Rc identity type".into());
            }
            let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) =
                body.params[index].pat.kind
            else {
                return Err("expected shared Rc identity binding".into());
            };
            let mut uses = IdentityUses {
                types: self,
                check: self.tcx.typeck_body(body.id()),
                binding,
                invalid: false,
            };
            uses.visit_expr(body.value);
            if uses.invalid {
                return Err("unsupported use of shared Rc<RefCell<_>> input".into());
            }
            self.witness_declarations
                .borrow_mut()
                .entry(RC_IDENTITY.into())
                .or_insert_with(|| {
                    format!("@derive(Copy)\npub struct {RC_IDENTITY} {{ token: u64 }}")
                });
            return Ok(RC_IDENTITY.into());
        }
        // Erase only a shared Rc input. The handle stays in Rust, and every
        // use must project the pointee without observing the allocation.
        let rc = self.rc_target(inner);
        let inner = rc.unwrap_or(inner);
        let Some(binding_root) = self.borrowed_root(ty) else {
            return self.signature_type(ty);
        };
        // A transparent wrapper carries the unique loan in place. Keep its
        // identity for use checking, even if two wrappers lend the same view.
        let loan = super::loan_wrapper_inner(self.tcx, inner)
            .filter(|&target| rc.is_none() && self.is_partial_view(target));
        let inner = loan.unwrap_or(inner);
        let root = loan
            .and_then(|ty| ty.ty_adt_def())
            .map_or(binding_root, |def| def.did());
        if loan.is_some() && !fixed_loan(self.tcx, body.value.hir_id.owner.def_id.to_def_id(), index) {
            return Err("unverified partial wrapper loan".into());
        }
        // A shared Debug read needs the complete table. The usual partial
        // view omits it. check_key_tables still proves each field access.
        if index == 0 && mutability == hir::Mutability::Not && loan.is_none() && rc.is_none()
            && self.owned_table_records.contains(&root)
            && self.debug_impl(body.value.hir_id.owner.def_id.to_def_id())
        {
            return self.signature_type(ty);
        }
        let view = self
            .views
            .get(&root)
            .filter(|view| !self.names.contains_key(&root)
                || (mutability == hir::Mutability::Not && (!view.cells.is_empty()
                    || !view.summaries.is_empty() || self.owned_table_records.contains(&root))));
        let env = ty::TypingEnv::post_analysis(self.tcx, body.value.hir_id.owner.def_id);
        if rc.is_some() {
            if !self.tcx.adt_def(root).is_struct()
                || view.is_some_and(|v| v.fields.is_empty())
                || (view.is_none() && !self.view_field(inner, env))
            {
                return Err(format!("unsupported Rc borrow {ty}"));
            }
        } else if view.is_none() {
            return self.signature_type(ty);
        }
        let pat = body.params[index].pat;
        if loan.is_none() && self.field_summary(body).is_some() {
            return self.view_type(root, inner);
        }
        if loan.is_none()
            && view.is_some_and(|v| !v.cells.is_empty())
            && self.cell_read(body).is_some()
        {
            return self.view_type(root, inner);
        }
        // The built-in Debug derive only formats fields through shared
        // references. It needs the complete slot as well as the cursor.
        if mutability == hir::Mutability::Not && index == 0 && loan.is_none() && rc.is_none()
            && self.derived_result_debug(body, inner)
            && let Some((_, mapped)) = self.result_slot(root, inner)
        {
            return Ok(mapped);
        }
        let result_slot = if mutability == hir::Mutability::Mut && loan.is_none() && rc.is_none() {
            self.result_slot(root, inner)
        } else {
            None
        };
        match pat.kind {
            PatKind::Binding(hir::BindingMode::NONE, binding, _, None) => {
                let mut scan = Uses {
                    types: self,
                    check: self.tcx.typeck_body(body.id()),
                    env,
                    places: HashMap::from([(binding, binding_root)]),
                    wrapped: loan.map(|_| (binding_root, root)),
                    view_tail: view_tail.filter(|_| loan.is_none()),
                    complete: view.is_none().then_some(root),
                    result_slot: result_slot.as_ref().map(|(field, _)| *field),
                    shared_projection: rc.is_some() || loan.is_some(),
                    optional_projection: false,
                    error: None,
                };
                scan.visit_expr(body.value);
                if let Some(reason) = scan.error {
                    return Err(reason);
                }
                if scan.shared_projection || scan.optional_projection {
                    // A reference into the projected value cannot inherit the
                    // lifetime of the original referent. Without a proof of
                    // provenance, reject loans escaping via either the return
                    // value or writeback to another parameter.
                    let sig = self
                        .tcx
                        .fn_sig(binding.owner.def_id)
                        .instantiate_identity()
                        .skip_binder();
                    let carries_loan =
                        |ty: Ty<'tcx>| ty.walk().any(|arg| arg.as_region().is_some());
                    if carries_loan(sig.output()) {
                        return Err("borrowed result from shared projection".into());
                    }
                    let independent = (rc.is_some() || !scan.shared_projection)
                        && independent_loan(sig.inputs(), index);
                    for (i, input) in sig.inputs().iter().enumerate() {
                        if i != index
                            && !independent
                            && let ty::Ref(_, inner, hir::Mutability::Mut) = *input.kind()
                            && carries_loan(inner)
                        {
                            return Err("borrowed writeback from shared projection".into());
                        }
                    }
                }
            }
            PatKind::Wild => (),
            _ => return Err("destructuring partial struct".into()),
        }
        if let Some((_, mapped)) = result_slot {
            Ok(mapped)
        } else if view.is_some() {
            self.view_type(root, inner)
        } else {
            self.signature_type(inner)
        }
    }
}

fn rc_leaf(ty: Ty<'_>) -> bool {
    ty.is_str() || (ty.is_primitive() && !super::wide_int(ty))
}

// A fresh late-bound loan of a concrete value can be as short as this call.
// It cannot be stored in an independently borrowed receiver, even if that
// receiver has lifetimes. Inspect the original signature before erasure.
fn independent_loan(inputs: &[Ty<'_>], index: usize) -> bool {
    let ty::Ref(region, handle, _) = *inputs[index].kind() else {
        return false;
    };
    matches!(region.kind(), ty::ReBound(..))
        && !handle.has_non_region_param()
        && !handle.walk().any(|arg| arg.as_region().is_some())
        && inputs.iter().enumerate().all(|(i, input)| {
            i == index || !input.walk().any(|arg| arg.as_region() == Some(region))
        })
}

fn moves_into_record(body: &hir::Body<'_>, index: usize) -> bool {
    let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = body.params[index].pat.kind else {
        return false;
    };
    let E::Block(block, _) = body.value.kind else { return false };
    let Some(expr) = block.expr else { return false };
    let E::Struct(_, fields, hir::StructTailExpr::None) = expr.kind else { return false };
    block.stmts.is_empty() && fields.iter().any(|field| local_path(field.expr, binding))
}

pub(crate) fn getter_tail<'tcx>(
    body: &'tcx hir::Body<'tcx>,
) -> Option<(hir::HirId, &'tcx hir::Expr<'tcx>)> {
    let [param] = body.params else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = param.pat.kind else {
        return None;
    };
    let E::Block(block, _) = body.value.kind else {
        return None;
    };
    if !block.stmts.is_empty() {
        return None;
    }
    Some((binding, block.expr?))
}

fn local_path(expr: &hir::Expr<'_>, binding: hir::HirId) -> bool {
    matches!(expr.kind, E::Path(hir::QPath::Resolved(_, path)) if path.res == Res::Local(binding))
}

struct IdentityUses<'a, 'tcx> {
    types: &'a Types<'tcx>,
    check: &'a ty::TypeckResults<'tcx>,
    binding: hir::HirId,
    invalid: bool,
}

impl<'tcx> Visitor<'tcx> for IdentityUses<'_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
        if self.invalid
            || self.types.rc_ptr_eq(self.check, expr).is_some()
            || self.types.rc_address(self.check, expr).is_some()
        {
            return;
        }
        if self
            .types
            .rc_identity_forward(self.check, expr)
            .is_some_and(|(_, _, binding)| binding == self.binding)
        {
            return;
        }
        if local_path(expr, self.binding) {
            self.invalid = true;
        } else if let E::Closure(closure) = expr.kind {
            self.visit_expr(self.types.tcx.hir_body(closure.body).value);
        } else {
            hir::intravisit::walk_expr(self, expr);
        }
    }
}

// The wrapper disappears from the ABI. Its only field must stay fixed
// along every edge, including cleanup. Reads of the loan itself and
// projections through it are distinct from writes to the reference slot.
fn fixed_loan(tcx: ty::TyCtxt<'_>, owner: DefId, index: usize) -> bool {
    use rustc_middle::mir::{
        self, ProjectionElem,
        visit::{PlaceContext, Visitor},
    };
    struct Check {
        arg: mir::Local,
        fixed: bool,
    }
    impl<'tcx> Visitor<'tcx> for Check {
        fn visit_place(&mut self, place: &mir::Place<'tcx>, context: PlaceContext, _: mir::Location) {
            if place.local != self.arg || !context.is_use() {
                return;
            }
            // The first dereference follows the argument, the second
            // follows its loan. Only the latter authorizes a write.
            let mut path = place.projection.iter();
            self.fixed &= path.next() == Some(ProjectionElem::Deref)
                && matches!(path.next(), Some(ProjectionElem::Field(field, _)) if field.as_usize() == 0)
                && (!context.is_mutating_use() || path.next() == Some(ProjectionElem::Deref));
        }
    }
    if !tcx.is_mir_available(owner) {
        return false;
    }
    let mir = tcx.optimized_mir(owner);
    let Some(arg) = mir.args_iter().nth(index) else {
        return false;
    };
    let mut check = Check { arg, fixed: true };
    check.visit_body(mir);
    check.fixed
}

// Check the source HIR, including operands that a lowering shortcut might
// elide. Only fixed reference aliases and reborrows for another checked
// local function can use a partial place without projecting a field.
struct Uses<'a, 'tcx> {
    types: &'a Types<'tcx>,
    check: &'a ty::TypeckResults<'tcx>,
    env: ty::TypingEnv<'tcx>,
    places: HashMap<hir::HirId, DefId>,
    wrapped: Option<(DefId, DefId)>,
    view_tail: Option<hir::HirId>,
    complete: Option<DefId>,
    result_slot: Option<Symbol>,
    shared_projection: bool,
    optional_projection: bool,
    error: Option<String>,
}

impl<'tcx> Visitor<'tcx> for Uses<'_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
        if self.error.is_some() || self.view_tail == Some(expr.hir_id) {
            return;
        }
        if let E::Path(hir::QPath::Resolved(_, path)) = expr.kind
            && let Res::Local(id) = path.res
            && let Some(&root) = self.places.get(&id)
        {
            self.error = self.check_place(expr, root).err();
        } else if let E::Closure(closure) = expr.kind {
            self.visit_expr(self.types.tcx.hir_body(closure.body).value);
        } else {
            hir::intravisit::walk_expr(self, expr);
        }
    }
}

impl<'tcx> Uses<'_, 'tcx> {
    // A view may erase the only type argument distinguishing two instances
    // of the same struct. Even if the resulting DefIds and Blood types match,
    // an implicit Deref between them can run user code or select another value.
    fn check_adjustments(&self, expr: &'tcx hir::Expr<'tcx>) -> Result<(), String> {
        let mut source = self.check.expr_ty(expr);
        for adjustment in self.check.expr_adjustments(expr) {
            if matches!(
                adjustment.kind,
                Adjust::Deref(DerefAdjustKind::Overloaded(_))
            ) && self.types.rc_target(source).is_none()
                && !source.is_box()
            {
                return Err(format!("custom deref of borrowed projection {source}"));
            }
            source = adjustment.target;
        }
        Ok(())
    }

    fn check_place(
        &mut self,
        expr: &'tcx hir::Expr<'tcx>,
        mut current: DefId,
    ) -> Result<(), String> {
        let tcx = self.types.tcx;
        let check = self.check;
        self.check_adjustments(expr)?;
        if let Some(slot) = self.result_slot {
            if tcx.hir_parent_iter(expr.hir_id).any(|(_, node)| {
                matches!(node, hir::Node::Expr(e) if matches!(e.kind, E::Closure(_)))
            }) {
                return Err("captured result loan".into());
            }
            // No aliases, replacement of the lender or whole-value transfers.
            // A local mutable receiver is checked independently at its entry.
            let hir::Node::Expr(parent) = tcx.parent_hir_node(expr.hir_id) else {
                return Err("stored result loan".into());
            };
            match parent.kind {
                E::Field(_, field) if field.name == slot => {
                    let hir::Node::Expr(place) = tcx.parent_hir_node(parent.hir_id) else {
                        return Err("stored result slot".into());
                    };
                    if matches!(place.kind, E::Unary(hir::UnOp::Deref, _))
                        && check.type_dependent_def_id(place.hir_id).is_none()
                        && check.expr_adjustments(parent).is_empty()
                        && let hir::Node::Expr(write) = tcx.parent_hir_node(place.hir_id)
                        && matches!(write.kind, E::Assign(lhs, _, _) if lhs.hir_id == place.hir_id)
                    {
                        return Ok(());
                    }
                    return Err("unproven result slot write".into());
                }
                E::Field(..) => (),
                E::MethodCall(_, receiver, _, _) if receiver.hir_id == expr.hir_id
                    && self.borrowed_input(parent, expr.hir_id) == Some(current)
                    && let Some(method) = check.type_dependent_def_id(parent.hir_id)
                    && method.is_local() && tcx.trait_of_assoc(method).is_none()
                    && matches!(check.expr_ty_adjusted(expr).kind(),
                        ty::Ref(_, _, hir::Mutability::Mut)) => return Ok(()),
                _ => return Err("unsupported result loan use".into()),
            }
        }
        if self
            .types
            .rc_leaf_adjustment(check.expr_ty(expr), check.expr_ty_adjusted(expr))
        {
            return Ok(());
        }
        let mut child = expr.hir_id;
        let mut parents = tcx.hir_parent_iter(child);
        if let Some((wrapper, target)) = self.wrapped
            && current == wrapper
        {
            let Some((_, hir::Node::Expr(field))) = parents.next() else {
                return Err("stored partial loan wrapper".into());
            };
            // Only the wrapper's own &mut field denotes this place. Never
            // reseat the loan, replace the referent or use a custom Deref.
            if !matches!(field.kind, E::Field(base, _) if base.hir_id == child)
                || check.expr_ty_adjusted(expr).ty_adt_def().map(|d| d.did()) != Some(wrapper)
                || check.field_index(field.hir_id).as_usize() != 0
            {
                return Err("whole use of partial loan wrapper".into());
            }
            self.check_adjustments(field)?;
            // A method with &mut access to the entire referent could
            // replace omitted fields. Lend it only as &T. Field writes
            // go through the ordinary per-field projection proof below.
            match tcx.parent_hir_node(field.hir_id) {
                hir::Node::Expr(next) => match next.kind {
                    E::Field(base, _) if base.hir_id == field.hir_id => {}
                    E::MethodCall(_, recv, _, _)
                        if recv.hir_id == field.hir_id
                            && matches!(check.expr_ty_adjusted(field).kind(),
                                ty::Ref(_, _, hir::Mutability::Not))
                            && self.borrowed_input(next, field.hir_id) == Some(target) =>
                    {
                        return Ok(());
                    }
                    _ => return Err("unverified partial loan projection".into()),
                },
                _ => return Err("stored partial loan".into()),
            }
            current = target;
            child = field.hir_id;
        }
        while let Some((_, parent)) = parents.next() {
            if let hir::Node::LetStmt(local) = parent
                && local.init.is_some_and(|init| init.hir_id == child)
                && local.els.is_none()
                && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind
                && self.types.borrowed_root(check.pat_ty(local.pat)) == Some(current)
            {
                self.places.insert(key, current);
                return Ok(());
            }
            let hir::Node::Expr(parent) = parent else {
                break;
            };
            match parent.kind {
                E::Assign(place, rhs, _)
                    if self.wrapped.is_none()
                        && self.types.exclusive_view_field(current).is_none()
                        && place.hir_id == child
                        && check.expr_ty_adjusted(place).peel_refs().ty_adt_def().map(|d| d.did())
                            == Some(current)
                        && check.expr_ty_adjusted(rhs).peel_refs().ty_adt_def().map(|d| d.did())
                            == Some(current) =>
                {
                    // Replacing one partial mirror with another mirror of the
                    // same type preserves every represented field. Omitted
                    // fields cannot be constructed or observed in this view;
                    // if a body does observe one, its own lowering rejects it.
                    return Ok(());
                }
                E::Field(base, field) => {
                    if check
                        .expr_ty_adjusted(base)
                        .peel_refs()
                        .ty_adt_def()
                        .map(|d| d.did())
                        != Some(current)
                    {
                        break;
                    }
                    if self.complete == Some(current) {
                        return Ok(());
                    }
                    let Some(&nested) = self
                        .types
                        .views
                        .get(&current)
                        .and_then(|v| v.fields.get(&field.name))
                    else {
                        return Err(format!(
                            "unavailable field {}.{field}",
                            tcx.def_path_str(current)
                        ));
                    };
                    let ty = check.expr_ty(parent);
                    if let Some(payload) = self.types.option_payload(ty)
                        && (nested.is_some() || self.types.rc_target(payload).is_some())
                    {
                        let Some((_, hir::Node::Expr(method))) = parents.next() else {
                            break;
                        };
                        if let E::MethodCall(_, _, [], _) = method.kind
                            && let Some(id) = check.type_dependent_def_id(method.hir_id)
                            && self.types.is_option_method(id)
                            && matches!(tcx.item_name(id).as_str(), "is_some" | "is_none")
                        {
                            return Ok(());
                        }
                        let Some((_, hir::Node::Expr(read))) = parents.next() else {
                            break;
                        };
                        if self.types.optional_rc_member(check, read).is_some() {
                            return Ok(());
                        }
                        let Some(nested) = nested else {
                            return Err(format!("only presence is available for {field}"));
                        };
                        if self
                            .types
                            .optional_projection(check, read)
                            .map(|f| f.hir_id)
                            != Some(parent.hir_id)
                        {
                            break;
                        }
                        self.check_adjustments(read)?;
                        self.optional_projection = true;
                        current = nested;
                        child = read.hir_id;
                        continue;
                    }
                    let Some(nested) = nested else {
                        if let ty::Ref(_, target, hir::Mutability::Mut) = *ty.kind()
                            && self.types.exclusive_view_field(current) == Some(field.name)
                        {
                            self.check_adjustments(parent)?;
                            if !matches!(base.kind, E::Path(_)) {
                                break;
                            }
                            if matches!(target.kind(), ty::Param(_)) {
                                if check.expr_ty(base).is_ref() && self.types.debug_struct_field(check, parent) {
                                    return Ok(());
                                }
                                if self.cursor_loan(base, parent, target) {
                                    self.shared_projection |= matches!(
                                        check.expr_ty(base).kind(),
                                        ty::Ref(_, _, hir::Mutability::Not)
                                    );
                                    return Ok(());
                                }
                                break;
                            }
                            if matches!(
                                check.expr_ty(base).kind(),
                                ty::Ref(_, _, hir::Mutability::Mut)
                            ) && self.reborrows_exclusive(parent, target)
                            {
                                return Ok(());
                            }
                            if check.expr_ty(base).is_ref() && self.reads_exclusive(parent, target)
                            {
                                self.shared_projection = true;
                                return Ok(());
                            }
                            break;
                        }
                        if self.types.shared_record_field(ty, self.env) {
                            let Some((_, hir::Node::Expr(next))) = parents.next() else {
                                break;
                            };
                            let direct = matches!(next.kind, E::Field(base, _) if base.hir_id == parent.hir_id)
                                && check.expr_ty_adjusted(parent) == ty.peel_refs();
                            let forwarded = matches!(check.expr_ty_adjusted(parent).kind(),
                                ty::Ref(_, inner, hir::Mutability::Not) if *inner == ty.peel_refs())
                                && self.borrowed_input(next, parent.hir_id) == ty.peel_refs().ty_adt_def().map(|d| d.did());
                            if !direct && !forwarded {
                                return Err(format!("whole use of shared record {field}"));
                            }
                            self.check_adjustments(parent)?;
                            self.shared_projection = true;
                            return Ok(());
                        }
                        // A generic field can hide a destructor or interior
                        // mutability at its point of use.
                        if !self.types.view_field(ty, self.env) {
                            return Err(format!("unsupported view field {field}: {ty}"));
                        }
                        return Ok(());
                    };
                    if let Some(target) = self.types.rc_target(ty) {
                        // The view stores the pointee's projected fields, never
                        // the handle. Require direct field access via Rc's
                        // built-in Deref. In particular, &mut owner must not
                        // permit replacing or swapping its Rc fields.
                        if check.expr_ty_adjusted(parent) != target
                            || !matches!(tcx.parent_hir_node(parent.hir_id),
                                hir::Node::Expr(hir::Expr { kind: E::Field(base, _), .. })
                                if base.hir_id == parent.hir_id)
                        {
                            return Err(format!("whole use of shared field {field}"));
                        }
                        self.shared_projection = true;
                    }
                    self.shared_projection |= ty.is_ref();
                    current = nested;
                }
                E::Unary(hir::UnOp::Deref, inner) if check.expr_ty(inner).is_ref() => {}
                _ if self.types.rc_projection(check, parent).is_some() => {
                    if rc_leaf(check.expr_ty(parent).peel_refs()) {
                        return Ok(());
                    }
                }
                E::AddrOf(hir::BorrowKind::Ref, ..) | E::DropTemps(_) => {}
                _ if (self.complete == Some(current)
                    || self.types.views.get(&current).is_some_and(|view| !view.summaries.is_empty())
                    || !self.types.names.contains_key(&current))
                    && self.borrowed_input(parent, child) == Some(current) =>
                {
                    return Ok(());
                }
                _ => break,
            }
            self.check_adjustments(parent)?;
            child = parent.hir_id;
        }
        Err(format!(
            "whole use of partial struct {}",
            tcx.def_path_str(current)
        ))
    }

    // The owner slot is the cursor itself. Permit trait dispatch on that
    // slot and writes through the reference, never a change of referent.
    fn cursor_loan(
        &self,
        base: &hir::Expr<'tcx>,
        field: &hir::Expr<'tcx>,
        target: Ty<'tcx>,
    ) -> bool {
        let tcx = self.types.tcx;
        let check = self.check;
        let ty::Ref(_, _, mode) = *check.expr_ty(base).kind() else { return false };
        let hir::Node::Expr(parent) = tcx.parent_hir_node(field.hir_id) else { return false };
        if let E::MethodCall(_, receiver, [_], _) = parent.kind
            && receiver.hir_id == field.hir_id
            && mode.is_mut()
            && matches!(check.expr_ty_adjusted(field).kind(),
                ty::Ref(_, inner, hir::Mutability::Mut) if *inner == target)
            && let Some(method) = check.type_dependent_def_id(parent.hir_id)
            && cursor_predicate(tcx, method)
            && check.node_args(parent.hir_id).type_at(0) == target
            && !self.types.borrowed(check.expr_ty(parent))
        {
            return true;
        }
        // A buffered reader is lent to one required BufRead method at a time.
        if let E::MethodCall(_, receiver, _, _) = parent.kind
            && receiver.hir_id == field.hir_id
            && mode.is_mut()
            && matches!(check.expr_ty_adjusted(field).kind(),
                ty::Ref(_, inner, hir::Mutability::Mut) if *inner == target)
            && let Some(method) = check.type_dependent_def_id(parent.hir_id)
            && matches!(tcx.def_path_str(method).as_str(),
                "std::io::BufRead::fill_buf" | "std::io::BufRead::consume")
            && check.node_args(parent.hir_id).type_at(0) == target
        {
            return true;
        }
        if !tcx.param_env(field.hir_id.owner.def_id).caller_bounds().any(|clause| {
            clause.as_trait_clause().is_some_and(|bound| {
                let bound = bound.skip_binder();
                bound.self_ty() == target && tcx.is_lang_item(bound.def_id(), LangItem::Iterator)
            })
        }) {
            return false;
        }
        if let E::Unary(hir::UnOp::Deref, _) = parent.kind {
            return mode == hir::Mutability::Mut
                && matches!(tcx.parent_hir_node(parent.hir_id),
                    hir::Node::Expr(hir::Expr {kind: E::Assign(place, rhs, _), ..})
                    if place.hir_id == parent.hir_id
                        && check.expr_ty(rhs) == target
                        && check.expr_adjustments(rhs).is_empty());
        }
        let E::MethodCall(_, receiver, [], _) = parent.kind else { return false };
        let Some(method) = check.type_dependent_def_id(parent.hir_id) else { return false };
        let ty::Ref(_, inner, access) = *check.expr_ty_adjusted(field).kind() else { return false };
        if receiver.hir_id != field.hir_id || (!mode.is_mut() && access.is_mut()) {
            return false;
        }
        if tcx.is_lang_item(method, LangItem::CloneFn) {
            return inner == target;
        }
        if tcx.trait_of_assoc(method) != tcx.lang_items().iterator_trait() {
            return false;
        }
        match tcx.item_name(method).as_str() {
            "next" => inner == target,
            // The standard Iterator impl for &mut I forwards size_hint to I.
            "size_hint" => inner == target || inner == check.expr_ty(field),
            _ => false,
        }
    }

    // A shared borrow of the holder can only lend its &mut field as &T.
    // Keep the actual call for normal local dispatch or checked external MIR.
    fn reads_exclusive(&self, field: &'tcx hir::Expr<'tcx>, target: Ty<'tcx>) -> bool {
        let tcx = self.types.tcx;
        let check = self.check;
        let hir::Node::Expr(call) = tcx.parent_hir_node(field.hir_id) else {
            return false;
        };
        if !matches!(call.kind, E::MethodCall(_, receiver, _, _) if receiver.hir_id == field.hir_id)
            || !matches!(check.expr_ty_adjusted(field).kind(),
                ty::Ref(_, inner, hir::Mutability::Not) if *inner == target)
            || self.types.borrowed(check.expr_ty(call))
            || target.has_non_region_param()
            || !target.is_freeze(tcx, self.env)
            || !self.types.snapshot_cloneable_data(target)
        {
            return false;
        }
        let Some(method) = check.type_dependent_def_id(call.hir_id) else {
            return false;
        };
        let sig = tcx.fn_sig(method).instantiate_identity().skip_binder();
        !sig.safety().is_unsafe()
            && matches!(sig.inputs(), [receiver, ..]
                if matches!(receiver.kind(), ty::Ref(_, _, hir::Mutability::Not)))
            && (method.is_local() || tcx.is_mir_available(method))
    }

    // Keep the reference itself fixed. The referent can be borrowed by
    // a checked method or passed to a visitor, possibly in a transparent
    // one-field wrapper. Reject redirection, stores and escaping aliases.
    fn reborrows_exclusive(&self, field: &'tcx hir::Expr<'tcx>, target: Ty<'tcx>) -> bool {
        let tcx = self.types.tcx;
        let check = self.check;
        let mut parents = tcx.hir_parent_iter(field.hir_id);
        let Some((_, hir::Node::Expr(next))) = parents.next() else {
            return false;
        };
        let Some(owner) = target.ty_adt_def() else {
            return false;
        };
        if let E::MethodCall(_, recv, args, _) = next.kind
            && recv.hir_id == field.hir_id
        {
            let ty::Ref(_, inner, mode) = *check.expr_ty_adjusted(field).kind() else {
                return false;
            };
            if inner != target || self.types.borrowed(check.expr_ty(next)) {
                return false;
            }
            if owner.did().is_local() {
                return self.borrowed_input(next, field.hir_id) == Some(owner.did());
            }
            // Lend the complete external record directly to a resolved
            // method. Mutable MIR lowering checks writes to the original
            // place. Exclude borrowed arguments and escaping results here.
            let Some(method) = check.type_dependent_def_id(next.hir_id) else {
                return false;
            };
            let generics = check.node_args(next.hir_id);
            return mode == hir::Mutability::Mut
                && check.expr_ty(next).is_unit()
                && !generics.has_non_region_param()
                && target.is_freeze(tcx, self.env)
                && self.types.snapshot_cloneable_data(target)
                && !self.types.is_partial_view(target)
                && args.iter().all(|arg| !self.types.borrowed(check.expr_ty_adjusted(arg)))
                && matches!(ty::Instance::try_resolve(tcx, self.env, method, generics),
                    Ok(Some(instance)) if !instance.def_id().is_local()
                        && tcx.is_mir_available(instance.def_id()));
        }
        if !owner.did().is_local() {
            return false;
        }
        let Some((_, hir::Node::Expr(borrow))) = parents.next() else {
            return false;
        };
        if !matches!(next.kind, E::Unary(hir::UnOp::Deref, _))
            || !matches!(borrow.kind, E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, _))
            || !check.expr_adjustments(field).is_empty()
            || !check.expr_adjustments(next).is_empty()
        {
            return false;
        }
        let argument = if let hir::Node::ExprField(field) = tcx.parent_hir_node(borrow.hir_id) {
            let hir::Node::Expr(wrapper) = tcx.parent_hir_node(field.hir_id) else {
                return false;
            };
            if !matches!(wrapper.kind, E::Struct(_, [_], hir::StructTailExpr::None))
                || super::loan_wrapper_inner(tcx, check.expr_ty(wrapper)) != Some(target)
            {
                return false;
            }
            wrapper
        } else {
            borrow
        };
        let hir::Node::Expr(call) = tcx.parent_hir_node(argument.hir_id) else {
            return false;
        };
        matches!(call.kind, E::MethodCall(_, recv, [arg], _)
            if arg.hir_id == argument.hir_id && matches!(check.expr_ty(recv).kind(), ty::Param(_)))
            && !self.types.borrowed(check.expr_ty(call))
    }

    // Imported workspace callees have already passed the same input_type check.
    // The normal call graph propagates a rejected body back to this caller.
    fn borrowed_input(&self, call: &hir::Expr<'tcx>, child: hir::HirId) -> Option<DefId> {
        let tcx = self.types.tcx;
        let check = self.check;
        let (mut id, generics, index) = match call.kind {
            E::Call(fun, args) => {
                let ty::FnDef(id, generics) = *check.expr_ty(fun).kind() else {
                    return None;
                };
                let index = args.iter().position(|arg| arg.hir_id == child)?;
                (id, generics.skip_binder(), index)
            }
            E::MethodCall(_, receiver, args, _) => {
                let index = std::iter::once(receiver)
                    .chain(args)
                    .position(|arg| arg.hir_id == child)?;
                (
                    check.type_dependent_def_id(call.hir_id)?,
                    check.node_args(call.hir_id),
                    index,
                )
            }
            _ => return None,
        };
        if !matches!(tcx.def_kind(id), DefKind::Fn | DefKind::AssocFn) {
            return None;
        }
        if tcx.trait_of_assoc(id).is_some()
            && let Ok(Some(instance)) = ty::Instance::try_resolve(tcx, self.env, id, generics)
        {
            id = instance.def_id();
        }
        let sig = tcx.fn_sig(id).instantiate_identity().skip_binder();
        let input = *sig.inputs().get(index)?;
        let borrowed = self.types.borrowed_root(input);
        let owned_partial = input
            .ty_adt_def()
            .map(|def| def.did())
            .filter(|root| self.types.views.contains_key(root) && !self.types.names.contains_key(root));
        let root = borrowed.or(owned_partial)?;
        if !id.is_local() && !self.types.imported_functions.contains(&id) {
            // MIR can inspect an external partial view. It cannot observe or
            // return the original shared handle after the host erased it.
            if !tcx.is_mir_available(id)
                || self.types.shared_handle_target(input.peel_refs()).is_some()
                || !self.types.views.contains_key(&root)
            {
                return None;
            }
        }
        if borrowed.is_none() && id.is_local() {
            return None;
        }
        Some(root)
    }
}

//! Interfaces are single-build artifacts. Cargo waits for a dependency's
//! metadata before type-checking its consumers, so rustc's stable crate ID
//! and definition index identify even re-exports and renamed dependencies.
use crate::program::{Effects, Function, Key, Program};
use crate::types::Types;
use crate::types::views::{ExportedView, View};
use hir::def::DefKind;
use hir::def_id::{CrateNum, DefId, DefIndex, LOCAL_CRATE};
use rustc_middle::ty::{self, TyCtxt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::{env, fs};

#[derive(Serialize, Deserialize)]
struct Export {
    name: String,
    into_string: Option<u32>,
    path_view: Option<(u32, String)>,
    variant_output: Option<String>,
    // DefIndex in the receiver ADT's crate, including through re-exports.
    box_field: Option<(u32, String)>,
    thread_ticket: Option<String>,
    owned: BTreeSet<usize>,
    copies: BTreeSet<u32>,
    ordered: BTreeSet<u32>,
    generics: Vec<String>,
    effects: Effects,
    error: Option<String>,
    error_value: bool,
    display_fmt: bool,
    quiet_fmt: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Interface {
    cow: Option<String>,
    types: BTreeMap<u32, String>,
    views: BTreeMap<u32, ExportedView>,
    functions: BTreeMap<u32, Export>,
}

pub struct Workspace {
    directory: PathBuf,
    namespace: String,
    crate_id: String,
}

fn crate_id(tcx: TyCtxt<'_>, krate: CrateNum) -> String {
    format!("{:016x}", tcx.stable_crate_id(krate).as_u64())
}

pub fn module_path(tcx: TyCtxt<'_>, mut id: DefId) -> Vec<String> {
    let mut path = Vec::new();
    while let Some(parent) = tcx.opt_parent(id) {
        if !parent.is_crate_root() && tcx.def_kind(parent) == DefKind::Mod {
            path.push(tcx.item_name(parent).to_string());
        }
        id = parent;
    }
    path.reverse();
    path
}

impl Workspace {
    pub fn load(tcx: TyCtxt<'_>) -> Option<Self> {
        let directory = env::var_os("BA_WORKSPACE")?.into();
        let name = tcx.crate_name(LOCAL_CRATE);
        let namespace = if env::var_os("CARGO_BIN_NAME").is_some() {
            let package = env::var("CARGO_PKG_NAME").unwrap().replace('-', "_");
            format!("ba_bin_{package}__{name}")
        } else {
            format!("ba_{name}")
        };
        Some(Self {
            directory,
            namespace,
            crate_id: crate_id(tcx, LOCAL_CRATE),
        })
    }

    pub fn report(&self) -> PathBuf {
        self.directory.join(format!("{}.json", self.crate_id))
    }

    pub fn import<'tcx>(
        &self,
        tcx: TyCtxt<'tcx>,
        types: &mut Types<'tcx>,
        functions: &mut HashMap<Key<'tcx>, Function<'tcx>>,
    ) {
        for &krate in tcx.crates(()) {
            let file = self.directory.join(format!("{}.api", crate_id(tcx, krate)));
            if !file.exists() {
                continue;
            }
            let api: Interface = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
            // Two unrelated declarations of the shared Cow would not unify.
            if api.cow.is_some() && types.imported_cow.is_some() && api.cow != types.imported_cow {
                continue;
            }
            if api.cow.is_some() {
                types.imported_cow = api.cow;
            }
            types.imported_crates.insert(krate);
            let definition = |index| DefId {
                krate,
                index: DefIndex::from_u32(index),
            };
            for (index, name) in api.types {
                types.names.insert(definition(index), name);
            }
            for (index, view) in api.views {
                let id = definition(index);
                types.views.insert(id, View::import(tcx, id, view));
            }
            for (index, export) in api.functions {
                let key = Key::original(definition(index));
                let box_dispatch = if let Some((index, input)) = export.box_field {
                    // A re-export can name a field in a third crate. Recover its
                    // DefId from the resolved receiver, never the forwarding fn.
                    let Ok(sig) = crate::program::normalized_signature(tcx, key) else {
                        continue;
                    };
                    let Some(first) = sig.inputs().first() else {
                        continue;
                    };
                    let ty::Ref(_, owner, _) = *first.kind() else {
                        continue;
                    };
                    let Some(adt) = owner.ty_adt_def() else {
                        continue;
                    };
                    let Some(field) = adt.all_fields().find(|f| f.did.index.as_u32() == index) else {
                        continue;
                    };
                    let receiver = crate::lower::BoxReceiver {
                        field: field.did,
                        input,
                    };
                    types.imported_boxes.insert(key.id, receiver.clone());
                    Some(crate::lower::BoxDispatch::imported(receiver))
                } else {
                    None
                };
                types.imported_functions.insert(key.id);
                if let Some(name) = &export.variant_output {
                    types.imported_variants.insert(key.id, name.clone());
                }
                functions.insert(
                    key,
                    Function {
                        name: export.name,
                        erased_borrows: box_dispatch.is_some(),
                        box_dispatch,
                        variant_output: export.variant_output.as_ref().map(|_| Default::default()),
                        output: export.variant_output.unwrap_or_default(),
                        imported_into_string: export.into_string,
                        imported_path_view: export.path_view,
                        imported_thread_ticket: export.thread_ticket,
                        owned: export.owned,
                        copies: export.copies,
                        ordered: export.ordered,
                        generics: export.generics,
                        effects: export.effects,
                        error: export.error,
                        error_value: export.error_value,
                        display_fmt: export.display_fmt,
                        quiet_fmt: export.quiet_fmt,
                        ..Function::default()
                    },
                );
            }
        }
    }

    pub fn export<'tcx>(
        &self,
        program: &Program<'tcx>,
        clone_needing: &HashSet<Key<'tcx>>,
        report: &mut Value,
    ) {
        let tcx = program.types.tcx;
        let mut api = Interface::default();
        let qualify = |name: &str| format!("{}.{name}", self.namespace);
        for (&id, name) in &program.types.names {
            if id.is_local() && matches!(tcx.def_kind(id), DefKind::Enum | DefKind::Struct) {
                api.types.insert(id.index.as_u32(), qualify(name));
            }
        }
        let emitted = report["definitions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        api.cow = program.types.imported_cow.clone()
            .or_else(|| program.types.cow_param_used.get().then(|| qualify("BaCow")));
        for (&id, view) in &program.types.views {
            if id.is_local()
                && let Some(view) = view.export(&self.namespace, &emitted)
            {
                api.views.insert(id.index.as_u32(), view);
            }
        }
        for (&key, f) in &program.functions {
            if !key.id.is_local()
                || key.args.is_some()
                || !tcx.visibility(key.id).is_public()
                || f.todo.is_some()
                || clone_needing.contains(&key)
                || !portable(tcx, key.id, f)
            {
                continue;
            }
            let variant_output = if f.variant_output.is_none() {
                None
            } else if f.output.contains('.') {
                Some(f.output.clone())
            } else if program.types.witness_declarations.borrow().get(&f.output)
                .is_some_and(|declaration| emitted.contains(declaration.as_str()))
            {
                Some(qualify(&f.output))
            } else {
                continue;
            };
            let box_field = if let Some(dispatch) = &f.box_dispatch {
                let receiver = &dispatch.receiver;
                let input = if receiver.field.is_local() {
                    if !program
                        .types
                        .witness_declarations
                        .borrow()
                        .get(&receiver.input)
                        .is_some_and(|decl| emitted.contains(decl.as_str()))
                    {
                        continue;
                    }
                    qualify(&receiver.input)
                } else {
                    receiver.input.clone()
                };
                Some((receiver.field.index.as_u32(), input))
            } else {
                None
            };
            let thread_ticket = if let Some(load) = &f.thread_load {
                if !load.projectable()
                    || !f.params.is_empty()
                    || tcx.generics_of(key.id).count() != 0
                    || crate::program::track_caller(tcx, key.id)
                    || !program.types.witness_declarations.borrow().get(&f.output)
                        .is_some_and(|decl| emitted.contains(decl.as_str()))
                {
                    continue;
                }
                Some(qualify(&f.output))
            } else {
                None
            };
            let mut effects = f.effects.clone();
            // An imported service already names its defining crate. Preserve
            // that identity when re-exporting through a chain of callers.
            // Locally required services must have a public declaration here.
            if effects.needs.iter().any(|name| {
                !name.contains('.')
                    && !program.types.witness_declarations.borrow().get(name)
                        .is_some_and(|declaration| emitted.contains(declaration.as_str()))
            }) {
                continue;
            }
            for names in [&mut effects.fails, &mut effects.needs] {
                *names = names.iter().map(|name| {
                    if name.contains('.') {
                        name.clone()
                    } else {
                        qualify(name)
                    }
                }).collect();
            }
            api.functions.insert(
                key.id.index.as_u32(),
                Export {
                    name: qualify(&f.name),
                    into_string: into_string_param(tcx, f),
                    path_view: path_view_param(tcx, key.id, f)
                        .map(|(index, name)| (index, qualify(&name))),
                    variant_output,
                    box_field,
                    thread_ticket,
                    generics: f.generics.clone(),
                    owned: f.owned.clone(),
                    copies: f.copies.clone(),
                    ordered: f.ordered.clone(),
                    effects,
                    error: f.error.as_deref().map(qualify),
                    error_value: f.error_value,
                    display_fmt: f.display_fmt,
                    quiet_fmt: f.display_fmt
                        && tcx.generics_of(key.id).own_counts().types == 0
                        && tcx.fn_sig(key.id).skip_binder().skip_binder().inputs().first()
                            .is_some_and(|ty| crate::program::quiet::quiet_display(tcx, *ty)),
                },
            );
        }
        fs::write(
            self.report().with_extension("api"),
            serde_json::to_vec(&api).unwrap(),
        )
        .expect("writing workspace interface");
        report["namespace"] = json!(self.namespace);
        report["manifest"] = json!(env::var("CARGO_MANIFEST_DIR").unwrap());
    }
}

// These conventions depend on the defining crate's local witnesses, loan
// projections or helper types. Keep existing MIR fallback for those calls.
fn portable<'tcx>(tcx: TyCtxt<'tcx>, id: DefId, f: &Function<'tcx>) -> bool {
    f.loan_projection.is_none()
        && f.output_constructor.is_none()
        && f.cell_setter.is_none()
        && f.any_type_id.is_none()
        && f.static_object.is_none()
        && !f.thread_owner.as_ref().is_some_and(|owner| owner.exchanges())
        && (!f.erased_borrows || f.box_dispatch.is_some())
        && (f.display_fmt || f.fmt_param.is_none())
        && f.callables.is_empty()
        && f.streams.is_empty()
        && f.readers.is_empty()
        && f.text_queries.is_empty()
        && f.projections.is_empty()
        && (into_string_param(tcx, f).is_some()
            || path_view_param(tcx, id, f).is_some()
            || f.traits.is_empty()
                && f.generics
                    .iter()
                    .all(|g| !g.contains(':') || g.ends_with(": Copy")))
        && f.params
            .iter()
            .map(|(_, ty)| ty)
            .chain((f.variant_output.is_none() && f.thread_load.is_none()).then_some(&f.output))
            .all(|ty| {
                !["Ext_", "BaCow", "BaIo", "BaTuple", "BaOpaque", "BaTrait_"]
                    .iter()
                    .any(|helper| ty.contains(helper))
            })
}

// A by-value AsRef<Path> argument with no other bound can only be viewed as
// a path or dropped. The caller passes the bytes as the defining crate's own
// Path snapshot, whose identity witness that crate supplies.
pub(super) fn path_view_param<'tcx>(tcx: TyCtxt<'tcx>, id: DefId, f: &Function<'tcx>) -> Option<(u32, String)> {
    let ([(owner, index)], [generic]) = (f.traits.as_slice(), f.generics.as_slice()) else {
        return None;
    };
    if !tcx.is_diagnostic_item(rustc_span::sym::AsRef, *owner)
        || !generic.ends_with(&format!(": {}", crate::types::trait_name(tcx, *owner)))
        || !tcx.sess.target.options.families.iter().any(|family| family == "unix")
    {
        return None;
    }
    let mut target = None;
    for clause in tcx.param_env(id).caller_bounds() {
        let bound = clause.as_trait_clause()?;
        let bound = bound.skip_binder();
        if tcx.is_lang_item(bound.def_id(), crate::LangItem::Sized)
            || tcx.is_lang_item(bound.def_id(), crate::LangItem::MetaSized)
        {
            continue;
        }
        let def = bound.trait_ref.args.types().nth(1)?.ty_adt_def()?;
        if bound.def_id() != *owner
            || !matches!(bound.self_ty().kind(), ty::Param(param) if param.index == *index)
            || !crate::types::is_std_path(tcx, def.did())
            || target.replace(def.did()).is_some()
        {
            return None;
        }
    }
    let sig = tcx.fn_sig(id).skip_binder().skip_binder();
    let mentions = |ty: ty::Ty<'tcx>| ty.walk().filter_map(|part| part.as_type())
        .any(|part| matches!(part.kind(), ty::Param(param) if param.index == *index));
    if mentions(sig.output())
        || sig.inputs().iter().any(|ty| !matches!(ty.kind(), ty::Param(_)) && mentions(*ty))
    {
        return None;
    }
    let name = tcx.def_path_str(target?).chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect::<String>();
    Some((*index, format!("Ext_{name}")))
}

// Only the defining crate declares this trait. Keep the parameter index
// so a consumer can check the actual Rust substitution before linking.
pub(super) fn into_string_param<'tcx>(tcx: TyCtxt<'tcx>, f: &Function<'tcx>) -> Option<u32> {
    let ([(owner, index)], [generic]) = (f.traits.as_slice(), f.generics.as_slice()) else {
        return None;
    };
    if !tcx.is_diagnostic_item(rustc_span::sym::Into, *owner)
        || !crate::types::encodes_trait_type_parameters(tcx, *owner)
    {
        return None;
    }
    let name = crate::types::trait_name(tcx, *owner);
    generic
        .ends_with(&format!(": {name}<str>"))
        .then_some(*index)
}

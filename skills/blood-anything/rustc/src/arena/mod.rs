//! Optional whole-body MIR lowering for signatures that cannot use ordinary
//! Blood values. Rust places become addresses in an invocation-owned arena.
//! Emit the control flow and data operations themselves, including closures.
//! The normal lowerer and its ownership checks never consume this ABI.
mod constants;
mod expr;
mod flow;

use hir::def_id::DefId;
use rustc_middle::{
    mir,
    ty::{self, Ty, TyCtxt},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

type Code = Result<String, String>;

#[derive(Default)]
struct Function {
    name: String,
    params: Vec<String>,
    result: String,
    body: String,
    calls: BTreeSet<String>,
    services: BTreeSet<String>,
    imports: BTreeMap<String, BTreeSet<String>>,
    error: Option<String>,
}

impl Function {
    fn host(&mut self, service: &str, symbol: &str) -> String {
        self.services.insert(service.to_owned());
        self.imports
            .entry(service.to_owned())
            .or_default()
            .insert(symbol.to_owned());
        format!("{symbol:?}")
    }

    fn code(&self) -> String {
        let mut args = "mut mem: BaMirMemory, cx: u64".to_owned();
        for n in 1..=self.params.len() {
            args.push_str(&format!(", a{n}: BaMirValue"));
        }
        let effects = if self.services.is_empty() {
            String::new()
        } else {
            format!(
                " needs {{ {} }}",
                self.services.iter().cloned().collect::<Vec<_>>().join(", ")
            )
        };
        format!(
            "pub fn {}({args}) -> BaMirValue{effects} {{\n{}\n}}",
            self.name, self.body
        )
    }

    fn signature(&self) -> Value {
        json!({"params":self.params, "result":self.result, "imports":self.imports})
    }
}

struct Emitter<'a, 'tcx> {
    tcx: TyCtxt<'tcx>,
    id: DefId,
    body: &'tcx mir::Body<'tcx>,
    names: &'a mut HashMap<DefId, String>,
    queue: &'a mut Vec<DefId>,
    taken: &'a HashMap<String, DefId>,
    f: &'a mut Function,
    lines: Vec<String>,
    next: u32,
}

impl<'tcx> Emitter<'_, 'tcx> {
    fn bind(&mut self, expr: String) -> String {
        let name = format!("v{}", self.next);
        self.next += 1;
        self.lines.push(format!("let {name} = {expr}"));
        name
    }

    fn local(&mut self, id: DefId) -> Result<String, String> {
        if !self.tcx.def_kind(id).is_fn_like()
            || !self.tcx.is_mir_available(id)
            || self.tcx.intrinsic(id).is_some()
        {
            return Err(format!("no MIR for {}", self.tcx.def_path_str(id)));
        }
        let name = self
            .names
            .entry(id)
            .or_insert_with(|| {
                self.queue.push(id);
                let mut symbol = format!("baMirHelper{}", self.queue.len());
                while self.taken.contains_key(&symbol) {
                    symbol.push('_');
                }
                symbol
            })
            .clone();
        self.f.calls.insert(name.clone());
        Ok(name)
    }

    fn ty(&self, operand: &mir::Operand<'tcx>) -> Ty<'tcx> {
        operand.ty(&self.body.local_decls, self.tcx)
    }

    fn place_ty(&self, place: mir::Place<'tcx>) -> Ty<'tcx> {
        place.ty(&self.body.local_decls, self.tcx).ty
    }
}

pub(super) fn translate(tcx: TyCtxt<'_>, originals: HashMap<String, DefId>, output: &mut Value) {
    let mut names = HashMap::new();
    let mut queue = Vec::new();
    for row in output["functions"].as_array().unwrap() {
        if row["todo"].is_null() {
            continue;
        }
        let name = row["name"].as_str().unwrap();
        let id = originals[name];
        if tcx.def_kind(id).is_fn_like() && tcx.is_mir_available(id) && tcx.intrinsic(id).is_none()
        {
            names.insert(id, name.to_owned());
            queue.push(id);
        }
    }
    if queue.is_empty() {
        return;
    }
    let roots = queue.len();
    let mut functions = BTreeMap::new();
    let mut i = 0;
    while i < queue.len() {
        let id = queue[i];
        i += 1;
        let body = tcx.optimized_mir(id);
        let mut f = Function {
            name: names[&id].clone(),
            params: body
                .args_iter()
                .map(|arg| body.local_decls[arg].ty.to_string())
                .collect(),
            result: body.return_ty().to_string(),
            ..Default::default()
        };
        let mut emitter = Emitter {
            tcx,
            id,
            body,
            names: &mut names,
            queue: &mut queue,
            taken: &originals,
            f: &mut f,
            lines: vec![],
            next: 0,
        };
        match emitter.emit() {
            Ok(code) => f.body = code,
            Err(error) => f.error = Some(format!("{}: {error}", tcx.def_path_str(id))),
        }
        functions.insert(f.name.clone(), f);
    }

    // Propagate both effects and failures through recursive components. A
    // missing body must never become an import of the rejected operation.
    loop {
        let mut changed = false;
        for id in queue.iter().rev() {
            let name = &names[id];
            if functions[name].error.is_some() {
                continue;
            }
            for target in functions[name].calls.clone() {
                if let Some(detail) = functions[&target].error.clone() {
                    functions.get_mut(name).unwrap().error =
                        Some(format!("blocked by {target}: {detail}"));
                    changed = true;
                    break;
                }
                let needs = functions[&target].services.clone();
                let set = &mut functions.get_mut(name).unwrap().services;
                let before = set.len();
                set.extend(needs);
                changed |= before != set.len();
            }
        }
        if !changed {
            break;
        }
    }
    let mut pending = Vec::new();
    for row in output["functions"].as_array_mut().unwrap() {
        if row["todo"].is_null() {
            continue;
        }
        let Some(f) = functions.get(row["name"].as_str().unwrap()) else {
            continue;
        };
        if let Some(reason) = &f.error {
            row["mir_error"] = json!(reason);
            continue;
        }
        pending.push(f.name.clone());
        row["mir"] = f.signature();
        row["mir"]["direct_blocker"] = row["todo"].take();
        row["mir"]["tag"] = json!(originals[&f.name].index.as_u32());
        row["calls"] = json!(f.calls);
        row["needs"] = json!(f.services);
        row["fails"] = json!([]);
        row["mut_params"] = json!([0]);
        row["code"] = json!(f.code());
        row["verifiable"] = json!(false);
    }
    if pending.is_empty() {
        return;
    }
    let mut used = HashSet::new();
    while let Some(name) = pending.pop() {
        if used.insert(name.clone()) {
            pending.extend(functions[&name].calls.clone());
        }
    }
    let defs = output["definitions"].as_array_mut().unwrap();
    defs.push(json!(include_str!("memory.blood")));
    defs.push(json!(include_str!("host.blood")));
    for source in crate::helpers::sources("baWideMulI128") {
        if !defs.iter().any(|text| text.as_str() == Some(&source)) {
            defs.push(json!(source));
        }
    }
    defs.push(json!(include_str!("integer.blood")));
    let mut helpers = Vec::new();
    for &id in &queue[roots..] {
        let f = &functions[&names[&id]];
        if used.contains(&f.name) {
            defs.push(json!(f.code()));
            let mut signature = f.signature();
            signature["tag"] = json!(id.index.as_u32());
            helpers.push(
                json!({"name":f.name, "rust":tcx.def_path_str(id), "mir":signature,
                "needs":f.services, "calls":f.calls}),
            );
        }
    }
    output["mir_helpers"] = json!(helpers);
}

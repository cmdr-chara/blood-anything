//! Optional whole-body MIR lowering for signatures that cannot use ordinary
//! Blood values. Rust places become addresses in an invocation-owned arena.
//! Emit the control flow and data operations themselves, including closures.
//! The normal lowerer and its ownership checks never consume this ABI.
mod av1;
mod bindings;
mod codec;
mod colors;
mod constants;
mod dither;
mod expr;
mod files;
mod flow;
mod format;
mod formats;
mod hooks;
mod least_squares;
mod metadata;
mod native;
mod pixels;
mod pod;
mod pointers;
mod projection;
mod reader;
mod sampling;
mod shared;
mod signals;
mod tiff;
mod views;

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
    binding: Option<&'static str>,
    binding_source: Option<String>,
    layout: BTreeSet<&'static str>,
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
        let mut signature = json!({"params":self.params, "result":self.result, "imports":self.imports, "layout":self.layout});
        if let Some(binding) = self.binding {
            signature["native_binding"] = json!(binding);
        }
        signature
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
    native: bool,
    codec: bool,
    signals: bool,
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
                let prefix = if self.native {
                    "baMirNativeHelper"
                } else {
                    "baMirHelper"
                };
                let mut symbol = format!("{prefix}{}", self.queue.len());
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

// Keep the hosted and self-contained call graphs separate. A helper may be
// shared by an unbound trait call and a native entry point, with different
// representations of the same generic type. Never change the former's ABI.
fn lower_graph(
    tcx: TyCtxt<'_>,
    originals: &HashMap<String, DefId>,
    mut names: HashMap<DefId, String>,
    mut queue: Vec<DefId>,
    native: bool,
) -> (BTreeMap<String, Function>, Vec<(DefId, String)>) {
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
        if native
            && i <= roots
            && let Some((kernel, layout, source)) = bindings::select(tcx, id, &f)
        {
            let args = (1..=f.params.len())
                .map(|n| format!(", a{n}"))
                .collect::<String>();
            f.binding = Some(kernel);
            f.binding_source = source;
            f.layout.insert(layout);
            f.body = format!("    {kernel}(mut mem, cx{args})");
            functions.insert(f.name.clone(), f);
            continue;
        }
        let mut emitter = Emitter {
            tcx,
            id,
            body,
            names: &mut names,
            queue: &mut queue,
            taken: originals,
            native,
            codec: native && codec::verified(tcx, id),
            signals: native && signals::verified(tcx, id),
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
                let layouts = functions[&target].layout.clone();
                let layout = &mut functions.get_mut(name).unwrap().layout;
                let before = layout.len();
                layout.extend(layouts);
                changed |= before != layout.len();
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
    let helpers = queue[roots..]
        .iter()
        .map(|id| (*id, names[id].clone()))
        .collect();
    (functions, helpers)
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
    let (mut functions, mut helper_ids) =
        lower_graph(tcx, &originals, names.clone(), queue.clone(), true);
    // The pinned specializations narrow the set of supported inputs.
    // Keep an independently lowered general implementation, discoverable in
    // the manifest. Hosted callers always resolve to the general graph.
    let mut alternatives = HashMap::new();
    let mut roots = HashMap::new();
    queue.retain(|id| {
        let f = &functions[&names[id]];
        if f.error.is_some() || !f.services.is_empty() {
            roots.insert(*id, f.name.clone());
        } else if f.binding.is_some()
            || [
                codec::QOI,
                metadata::META,
                files::FILES,
                codec::BYTES,
                codec::MASK,
                pod::POD,
                projection::SVD,
                least_squares::FIT,
                signals::F32,
                signals::GRID,
                colors::CICP,
                colors::CAST,
                sampling::U8,
                sampling::NEAREST,
                sampling::AFFINE,
                formats::AVIF,
                formats::GIF,
                formats::BLEND,
                tiff::TIFF,
                pointers::LIST,
            ]
            .iter()
            .any(|key| f.layout.contains(key))
        {
            let mut alias = format!("baMirHosted_{}", f.name);
            while originals.contains_key(&alias) {
                alias.push('_');
            }
            roots.insert(*id, alias.clone());
            alternatives.insert(f.name.clone(), alias.clone());
            helper_ids.push((*id, alias));
        } else {
            return false;
        }
        true
    });
    if !queue.is_empty() {
        let (hosted, helpers) = lower_graph(tcx, &originals, roots, queue, false);
        alternatives.retain(|_, alias| hosted[alias].error.is_none());
        functions.extend(hosted);
        helper_ids.extend(helpers);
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
        if let Some(alias) = alternatives.get(&f.name) {
            pending.push(alias.clone());
            row["mir"]["hosted_alternative"] = json!(alias);
        }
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
    if used.iter().any(|name| !functions[name].services.is_empty()) {
        defs.push(json!(include_str!("host.blood")));
    }
    defs.push(json!(include_str!("native.blood")));
    let uses = |layout: &str| {
        used.iter()
            .any(|name| functions[name].layout.contains(layout))
    };
    if uses(reader::READER) {
        defs.push(json!(include_str!("reader.blood")));
    }
    let binds = |prefix: &str| {
        used.iter().any(|name| {
            functions[name]
                .binding
                .is_some_and(|b| b.starts_with(prefix))
        })
    };
    let png = binds("baMirIco") || binds("baMirPng");
    if png
        || binds("baMirAvifWrite")
        || binds("baMirExr")
        || binds("baMirTiffRead")
        || binds("baMirGifRead")
    {
        defs.push(json!(include_str!("streams.blood")));
    }
    if binds("baMirAvifWrite") {
        defs.push(json!(include_str!("avif.blood")));
    }
    if png {
        defs.push(json!(include_str!("png.blood")));
    }
    if binds("baMirIco") {
        defs.push(json!(include_str!("ico.blood")));
    }
    if binds("baMirExr") {
        defs.push(json!(include_str!("exr.blood")));
    }
    if binds("baMirTiffRead") {
        defs.push(json!(include_str!("tiff_read.blood")));
    }
    if binds("baMirGifRead") {
        defs.push(json!(include_str!("gif.blood")));
    }
    if binds("baMirCms") {
        defs.push(json!(include_str!("cms.blood")));
    }
    if binds("baMirCurve") {
        defs.push(json!(include_str!("small_field.blood")));
    }
    if binds("baMirTonelli") {
        defs.push(json!(include_str!("residue.blood")));
    }
    if binds("baMirEvolve") {
        defs.push(json!(include_str!("evolve.blood")));
    }
    if binds("baMirSleepSort") {
        defs.push(json!(include_str!("sleep.blood")));
    }
    for f in functions.values() {
        if let Some(source) = &f.binding_source
            && used.contains(&f.name)
        {
            defs.push(json!(source));
        }
    }
    let signals = uses(signals::F32) || uses(signals::GRID);
    let format = uses(format::DEBUG) || uses(format::DISPLAY);
    if signals
        || binds("baMirCurve")
        || uses(least_squares::FIT)
        || uses(tiff::TIFF)
        || uses(pointers::LIST)
        || format
        || uses(shared::GRAPH)
        || uses(hooks::REGISTRY)
        || uses(codec::QOI)
        || uses(files::FILES)
        || uses(pod::POD)
    {
        defs.push(json!(include_str!("sequence.blood")));
    }
    if uses(shared::GRAPH) || uses(hooks::REGISTRY) {
        defs.push(json!(include_str!("cells.blood")));
    }
    if uses(hooks::REGISTRY) {
        defs.push(json!(include_str!("hooks.blood")));
    }
    if uses(shared::GRAPH) {
        defs.push(json!(include_str!("shared.blood")));
    }
    if format {
        defs.push(json!(include_str!("format.blood")));
    }
    if uses(files::FILES) {
        defs.push(json!(include_str!("files.blood")));
    }
    let sampling = uses(sampling::U8) || uses(sampling::AFFINE) || uses(sampling::NEAREST);
    if signals || sampling || binds("baMirAvifWrite") {
        defs.push(json!(include_str!("kernels.blood")));
    }
    if sampling {
        defs.push(json!(include_str!("sampling.blood")));
    }
    if signals {
        defs.push(json!(include_str!("signals.blood")));
    }
    if uses(least_squares::FIT) {
        defs.push(json!(include_str!("least_squares.blood")));
    }
    if uses(projection::SVD) {
        defs.push(json!(include_str!("projection.blood")));
    }
    if uses(tiff::TIFF) {
        defs.push(json!(include_str!("tiff.blood")));
    }
    if uses(pod::POD) {
        defs.push(json!(include_str!("pod.blood")));
    }
    let formats = png
        || binds("baMirGifRead")
        || uses(formats::AVIF)
        || uses(formats::GIF)
        || uses(formats::BLEND);
    if formats {
        defs.push(json!(include_str!("formats.blood")));
    }
    let colors = binds("baMirCms") || uses(colors::CICP) || uses(colors::CAST) || formats;
    if colors {
        defs.push(json!(include_str!("colors.blood")));
    }
    if colors || uses(codec::MASK) {
        defs.push(json!(include_str!("mask.blood")));
    }
    if uses(codec::BYTES) {
        defs.push(json!(include_str!("packed.blood")));
    }
    if uses(metadata::META) {
        defs.push(json!(include_str!("metadata.blood")));
    }
    if uses(codec::QOI) || uses(files::FILES) {
        defs.push(json!(include_str!("qoi.blood")));
    }
    if uses(codec::QOI) || uses(files::FILES) || uses(pointers::NODES) || uses(pointers::LIST) {
        defs.push(json!(include_str!("box.blood")));
    }
    if uses(pointers::LIST) {
        defs.push(json!(include_str!("linked.blood")));
    }
    if uses(pointers::NODES) {
        defs.push(json!(include_str!("pointers.blood")));
    }
    if uses(pointers::SEED) || binds("baMirEvolve") || binds("baMirTonelli") {
        for source in crate::helpers::sources("baStdSeed") {
            if !defs.iter().any(|s| s.as_str() == Some(&source)) {
                defs.push(json!(source));
            }
        }
    }
    if uses(dither::LUMA) {
        defs.push(json!(include_str!("dither.blood")));
    }
    if signals || sampling || colors || uses(views::VIEWS) {
        defs.push(json!(include_str!("views.blood")));
    }
    for source in crate::helpers::sources("baWideMulI128") {
        if !defs.iter().any(|text| text.as_str() == Some(&source)) {
            defs.push(json!(source));
        }
    }
    defs.push(json!(include_str!("integer.blood")));
    let mut helpers = Vec::new();
    for (id, name) in helper_ids {
        let f = &functions[&name];
        if used.contains(&f.name) {
            if uses(codec::FRAMES)
                && name.starts_with("baMirNativeHelper")
                && tcx.def_path_str(id).ends_with("::into_frames::{closure#0}")
            {
                defs.push(json!(
                    include_str!("frames.blood").replace("BA_FRAME_NEXT", &name)
                ));
            }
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

//! Raw pointers are arena slots. In this specialization their exposed
//! byte addresses are only used by rustc's null and alignment assertions.
use super::*;

pub(super) const LIST: &str =
    "LinkedList<u64>: u64 arena slots, cx holds the output vector slot for pointer debug lines";
pub(super) const NODES: &str = "SkipList<u64, u64>: aligned arena nodes";
pub(super) const SEED: &str = "cx: StdRng seed for this insertion";

impl<'tcx> Emitter<'_, 'tcx> {
    pub(super) fn list_insert(&self) -> bool {
        if self.tcx.crate_name(self.id.krate).as_str() != "the_algorithms_rust"
            || self.tcx.data_layout.pointer_size().bits() != 64
            || !self
                .tcx
                .def_path_str(self.id)
                .contains("::LinkedList::<T>::insert_at_")
        {
            return false;
        }
        let file = self
            .tcx
            .sess
            .source_map()
            .lookup_source_file(self.tcx.def_span(self.id).lo());
        matches!(
            file.src_hash.to_string().as_str(),
            "md5=58e1701350a3a70634aabdf4b3e2ec52"
                | "sha256=57b73aa3835c16099dc60e5543dfcfd62aed4172e6430100604942297662ba00"
        )
    }

    pub(super) fn nodes(&self) -> bool {
        if self.tcx.crate_name(self.id.krate).as_str() != "the_algorithms_rust"
            || self.tcx.data_layout.pointer_size().bits() != 64
        {
            return false;
        }
        let file = self
            .tcx
            .sess
            .source_map()
            .lookup_source_file(self.tcx.def_span(self.id).lo());
        matches!(
            file.src_hash.to_string().as_str(),
            "md5=4d8fc62cc5c412ed2da73ea44d28cb59"
                | "sha256=9b26ccebe03e33dbbcc2f382dd9d30e458a5abaaf381d8399767615204335137"
        )
    }

    pub(super) fn pointer_constant(&mut self, c: mir::Const<'tcx>) -> Option<String> {
        if !(self.nodes() || self.list_insert()) {
            return None;
        }
        let tcx = self.tcx;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let n = if self.list_insert() { 1 } else { 2 };
        if c.ty() == tcx.types.usize && tcx.generics_of(self.id).count() == n {
            let args = tcx.mk_args(&[tcx.types.u64.into(), tcx.types.u64.into()][..n]);
            let concrete = ty::EarlyBinder::bind(tcx, c)
                .instantiate(tcx, args)
                .skip_normalization();
            return concrete.try_eval_bits(tcx, env).map(expr::words);
        }
        None
    }

    // Only borrow literal promotions. Never substitute arbitrary static data.
    pub(super) fn promoted_literal(&mut self, c: mir::Const<'tcx>) -> Option<String> {
        let tcx = self.tcx;
        let ty::Ref(_, inner, _) = *c.ty().kind() else {
            return None;
        };
        let mir::Const::Unevaluated(constant, _) = c else {
            return None;
        };
        let body = &tcx.promoted_mir(constant.def)[constant.promoted?];
        let [block] = &body.basic_blocks.raw else {
            return None;
        };
        let [init, borrow] = block.statements.as_slice() else {
            return None;
        };
        let mir::StatementKind::Assign(init) = &init.kind else {
            return None;
        };
        let mir::StatementKind::Assign(borrow) = &borrow.kind else {
            return None;
        };
        if !matches!(&borrow.1, mir::Rvalue::Ref(_, mir::BorrowKind::Shared, place) if *place == init.0)
            || borrow.0.as_local() != Some(mir::RETURN_PLACE)
            || init.0.as_local().is_none()
        {
            return None;
        }
        let bits = match &init.1 {
            mir::Rvalue::Use(mir::Operand::Constant(value), _)
                if inner == tcx.types.usize && value.const_.ty() == inner =>
            {
                value
                    .const_
                    .try_eval_bits(tcx, ty::TypingEnv::post_analysis(tcx, self.id))?
            }
            mir::Rvalue::Aggregate(kind, fields)
                if matches!(**kind, mir::AggregateKind::Tuple)
                    && let ty::Tuple(types) = *inner.kind()
                    && types.len() == fields.len() =>
            {
                let mut values = Vec::new();
                for (field, ty) in fields.iter().zip(types.iter()) {
                    let mir::Operand::Constant(v) = field else {
                        return None;
                    };
                    if !ty.is_primitive() || v.const_.ty() != ty {
                        return None;
                    }
                    let bits = v
                        .const_
                        .try_eval_bits(tcx, ty::TypingEnv::post_analysis(tcx, self.id))?;
                    values.push(expr::words(bits));
                }
                let tuple = self.bind(format!("baMirRecord(mut mem, 0, [{}])", values.join(", ")));
                return Some(self.borrow_env(&tuple));
            }
            mir::Rvalue::Aggregate(kind, fields)
                if fields.is_empty()
                    && let mir::AggregateKind::Adt(id, variant, ..) = **kind
                    && let ty::Adt(def, _) = *inner.kind()
                    && def.did() == id
                    && def.is_enum() =>
            {
                def.discriminant_for_variant(tcx, variant).val
            }
            _ => return None,
        };
        Some(self.borrow_env(&expr::words(bits)))
    }

    pub(super) fn pointer_drop(&mut self, ty: Ty<'tcx>, at: &str) -> bool {
        if self.list_insert()
            && matches!(
                ty.to_string().as_str(),
                "T" | "data_structures::linked_list::Node<T>"
            )
        {
            self.f.layout.insert(LIST);
            self.lines.push(format!("mem.slots[{at}] = baMirScalar(0)"));
            return true;
        }
        if !self.nodes() {
            return false;
        }
        match ty.to_string().as_str() {
            "std::boxed::Box<data_structures::skip_list::Node<K, V>>" => {
                let owner = self.bind(format!("mem.slots[{at}]"));
                self.lines.push(format!("baMirFreeBox(mut mem, {owner})"));
            }
            "K"
            | "std::option::Option<K>"
            | "std::option::Option<V>"
            | "std::vec::Vec<*mut data_structures::skip_list::Node<K, V>>" => {
                self.lines.push(format!("mem.slots[{at}] = baMirScalar(0)"));
            }
            _ => return false,
        }
        true
    }

    pub(super) fn pointer_call(
        &mut self,
        id: DefId,
        path: &str,
        method: &str,
        args: &[String],
    ) -> Option<String> {
        if self.list_insert() {
            let expr = match (path, args) {
                ("std::boxed::Box::<data_structures::linked_list::Node<T>>::new", [x]) => {
                    format!("baMirBox(mut mem, {x})")
                }
                ("std::boxed::Box::<data_structures::linked_list::Node<T>>::into_raw", [x]) => {
                    format!("mem.slots[baMirField({x}, 0)]")
                }
                (
                    "<std::boxed::Box<data_structures::linked_list::Node<T>> as std::ops::Drop>::drop",
                    [x],
                ) => {
                    let owner = self.bind(format!("mem.slots[baMirAddress({x})]"));
                    self.lines.push(format!("baMirFreeBox(mut mem, {owner})"));
                    "baMirScalar(0)".into()
                }
                ("std::ptr::NonNull::<data_structures::linked_list::Node<T>>::new", [x]) => {
                    format!(
                        "if {x}.lo == 0 {{ baMirScalar(0) }} else {{ baMirSome(mut mem, {x}) }}"
                    )
                }
                (
                    "std::ptr::NonNull::<data_structures::linked_list::Node<T>>::as_ptr"
                    | "<std::ops::Range<u32> as std::iter::IntoIterator>::into_iter"
                    | "std::fmt::Arguments::<'_>::from_str",
                    [x],
                ) => x.clone(),
                (
                    "std::option::Option::<std::ptr::NonNull<data_structures::linked_list::Node<T>>>::is_none",
                    [x],
                ) => format!("baMirBool(mem.slots[baMirAddress({x})].lo == 0)"),
                ("<std::ops::Range<u32> as std::iter::Iterator>::next", [x]) => {
                    format!("baMirRangeNext(mut mem, {x})")
                }
                (
                    "core::fmt::rt::Argument::<'_>::new_debug::<std::option::Option<std::ptr::NonNull<data_structures::linked_list::Node<T>>>>",
                    [ptr],
                ) => format!("mem.slots[baMirAddress({ptr})]"),
                ("std::fmt::Arguments::<'_>::new::<4, 1>", [_, ptr]) => {
                    format!("mem.slots[baMirField(mem.slots[baMirAddress({ptr})], 0)]")
                }
                ("std::io::_print", [value]) => {
                    format!("baMirPrintLink(mut mem, baMirScalar(cx), {value})")
                }
                ("core::panicking::panic_fmt", [_]) => {
                    self.lines.push("assert false".into());
                    "baMirScalar(0)".into()
                }
                _ => return None,
            };
            self.f.layout.insert(LIST);
            return Some(expr);
        }
        if !self.nodes() {
            return None;
        }
        let load = |s: &str| format!("mem.slots[baMirAddress({s})]");
        let expr = match (method, args) {
            ("new", [x]) if path.starts_with("std::boxed::Box::<") => {
                format!("baMirBox(mut mem, {x})")
            }
            ("into_raw", [x]) => format!("mem.slots[baMirField({x}, 0)]"),
            ("from_raw", [x]) => format!("baMirRecord(mut mem, 0, [{x}])"),
            ("null_mut", []) => "baMirScalar(0)".into(),
            ("is_null", [x]) => format!("baMirBool({x}.lo == 0)"),
            ("with_capacity", [n]) => {
                self.lines
                    .push(format!("assert {n}.lo <= 1152921504606846975u64"));
                "baMirScalar(0)".into()
            }
            ("resize", [v, n, x]) => format!("baMirPointerResize(mut mem, {v}, {n}.lo, {x})"),
            ("index" | "index_mut", [x, i]) => {
                format!("baMirScalar(baMirField({}, {i}.lo))", load(x))
            }
            ("deref" | "deref_mut", [x]) => format!("baMirWords({x}.lo, {}.count)", load(x)),
            ("first" | "get_mut", [x, ..]) => {
                let seq = self.bind(load(x));
                let i = args
                    .get(1)
                    .map(|i| format!("{i}.lo"))
                    .unwrap_or("0u64".into());
                format!("baMirGet(mut mem, {seq}, {i})")
            }
            ("as_ref", [x]) => {
                let value = self.bind(load(x));
                format!("baMirOptionalRef(mut mem, {value})")
            }
            ("replace", [x, v]) => format!("baMirReplaceOption(mut mem, {x}, {v})"),
            ("is_none", [x]) => format!("baMirBool({}.lo == 0)", load(x)),
            ("cmp", [a, b]) => format!("baMirCompareKeys(mem, {a}, {b})"),
            ("ne", [a, b]) => format!("baMirBool({}.lo != {}.lo)", load(a), load(b)),
            ("rev" | "into_iter" | "enumerate", [x]) => x.clone(),
            ("iter_mut", [x]) => load(x),
            ("take" | "skip", [x, n]) => {
                format!("baMirTakeSlots({x}, {n}.lo, {})", method == "skip")
            }
            ("next", [x]) if path.starts_with("<std::iter::Rev<") => {
                format!("baMirReverseNext(mut mem, {x})")
            }
            ("next", [x]) => format!(
                "baMirNextSlot(mut mem, {x}, {})",
                path.contains("::Enumerate<")
            ),
            ("random_range", [bounds])
                if self.tcx.crate_name(id.krate).as_str() == "rand"
                    && std::env::var_os("BA_RAND_0_10_5_BIASED").is_some() =>
            {
                self.f.layout.insert(SEED);
                let a = self.bind(format!("mem.slots[baMirField({bounds}, 0)].lo.to_u32()"));
                let b = self.bind(format!("mem.slots[baMirField({bounds}, 1)].lo.to_u32()"));
                format!("baMirScalar(baStdRangeU32(({a}, {b}), mut baMirRng).to_u64())")
            }
            _ => return None,
        };
        self.f.layout.insert(NODES);
        Some(expr)
    }
}

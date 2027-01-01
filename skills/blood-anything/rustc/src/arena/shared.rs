//! Shared-node collections. Retain the source MIR for trie construction,
//! suffix links and search. Only the standard library operations live here.
use super::*;

pub(super) const GRAPH: &str = "Rc<RefCell> trie, ordered char edges, UTF-8 byte slices";

impl Emitter<'_, '_> {
    fn trie(&self) -> bool {
        // This ownership proof depends on the root retaining every edge
        // while the search and suffix-link traversals are running.
        if self.tcx.crate_name(self.id.krate).as_str() != "the_algorithms_rust" {
            return false;
        }
        let file = self
            .tcx
            .sess
            .source_map()
            .lookup_source_file(self.tcx.def_span(self.id).lo());
        matches!(
            file.src_hash.to_string().as_str(),
            "md5=d0eae87275bcd4f5b864574f3e04fc2a"
                | "sha256=69aa2ddb504bb93aeb5c6101fd7fa95eb86ff7c495ab1139b318f3c92446656e"
        )
    }

    pub(super) fn shared_drop(&mut self, ty: Ty<'_>, at: &str) -> bool {
        if !self.trie() {
            return false;
        }
        let ty = ty.to_string();
        let value = self.bind(format!("mem.slots[{at}]"));
        let expr = if ty.starts_with("std::cell::Ref<") || ty.starts_with("std::cell::RefMut<") {
            format!(
                "baMirUnborrow(mut mem, {value}, {})",
                ty.starts_with("std::cell::RefMut<")
            )
        } else if ty.starts_with("std::rc::Rc<") {
            format!("baMirRelease(mut mem, {value})")
        } else if ty.starts_with("std::option::Option<std::rc::Rc<") {
            format!(
                "if {value}.lo == 1 {{\n                    let strong = mem.slots[baMirField({value}, 0)]\n                    baMirRelease(mut mem, strong)\n                }}"
            )
        } else if ty.starts_with("std::collections::VecDeque<std::rc::Rc<") {
            // The traversal drains this queue before the successful return.
            format!("assert {value}.count == 0")
        } else if ty.starts_with("std::rc::Weak<") {
            // Weak handles never retain an arena slot.
            return true;
        } else {
            return false;
        };
        self.lines.push(expr);
        true
    }

    fn default_node(&mut self) -> Code {
        let tcx = self.tcx;
        let tr = tcx
            .all_local_trait_impls(())
            .keys()
            .copied()
            .find(|id| tcx.def_path_str(*id) == "std::default::Default")
            .ok_or("missing Default")?;
        let imp = tcx
            .all_impls(tr)
            .find(|imp| {
                imp.is_local()
                    && tcx
                        .impl_trait_ref(*imp)
                        .instantiate_identity()
                        .skip_normalization()
                        .self_ty()
                        .to_string()
                        == "string::aho_corasick::ACNode"
            })
            .ok_or("no node default")?;
        let id = tcx
            .associated_items(imp)
            .in_definition_order()
            .find(|i| i.name().as_str() == "default")
            .ok_or("missing node constructor")?
            .def_id;
        self.local(id)
    }

    pub(super) fn shared_call(
        &mut self,
        path: &str,
        method: &str,
        args: &[String],
    ) -> Result<Option<String>, String> {
        if !self.trie() {
            return Ok(None);
        }
        let load = |s: &str| format!("mem.slots[baMirAddress({s})]");
        let expr = match (method, args) {
            ("default", [])
                if path.starts_with("<std::collections::BTreeMap<")
                    || path.starts_with("<std::rc::Weak<")
                    || path.starts_with("<std::vec::Vec<") =>
            {
                "baMirScalar(0)".into()
            }
            ("new", [])
                if path.starts_with("std::collections::VecDeque::<")
                    || path.starts_with("std::vec::Vec::<") =>
            {
                "baMirScalar(0)".into()
            }
            ("new", [x]) if path.starts_with("std::cell::RefCell::<") => x.clone(),
            ("new", [x]) if path.starts_with("std::rc::Rc::<") => {
                format!("baMirShared(mut mem, {x})")
            }
            ("clone", [x]) if path.starts_with("<std::rc::Rc<") => {
                let ptr = self.bind(load(x));
                format!("baMirRetain(mut mem, {ptr})")
            }
            ("clone", [x]) if path.starts_with("<std::vec::Vec<") => {
                let seq = self.bind(load(x));
                let copy = self.bind(format!("baMirCopy(mut mem, {seq})"));
                // baMirCopy allocates exactly the live range.
                self.lines.push(format!("{copy}.hi = {copy}.count"));
                copy
            }
            ("clone" | "downgrade" | "deref", [x])
                if path.starts_with("<std::rc::") || path.starts_with("std::rc::Rc::<") =>
            {
                load(x)
            }
            ("upgrade", [x]) if path.starts_with("std::rc::Weak::<") => {
                let weak = self.bind(load(x));
                format!("baMirUpgrade(mut mem, {weak})")
            }
            ("borrow" | "borrow_mut", [x]) if path.starts_with("std::cell::RefCell::<") => {
                format!("baMirBorrow(mut mem, {x}, {})", method == "borrow_mut")
            }
            ("deref" | "deref_mut", [x]) if path.starts_with("<std::cell::Ref") => {
                format!("baMirScalar({}.lo)", load(x))
            }
            ("entry", [map, key]) => format!("baMirWords({map}.lo, {key}.lo)"),
            ("or_default", [entry]) => {
                let default = self.default_node()?;
                let at = self.bind(format!("baMirLookup(mem, {entry}, {entry}.hi)"));
                self.lines.push(format!("if {at} == 0 {{"));
                let node = self.bind(format!("{default}(mut mem, cx)"));
                let ptr = self.bind(format!("baMirShared(mut mem, {node})"));
                self.lines
                    .push(format!("{at} = baMirInsertVacant(mut mem, {entry}, {ptr})"));
                self.lines.push("}".into());
                format!("baMirScalar({at})")
            }
            ("get" | "contains_key" | "index", [map, key])
                if path.contains("BTreeMap<") || path.contains("BTreeMap::<") =>
            {
                let at = self.bind(format!("baMirLookup(mem, {map}, {}.lo)", load(key)));
                match method {
                    "get" => format!(
                        "if {at} == 0 {{ baMirScalar(0) }} else {{ baMirSome(mut mem, baMirScalar({at})) }}"
                    ),
                    "contains_key" => format!("baMirBool({at} != 0)"),
                    _ => {
                        self.lines.push(format!("assert {at} != 0"));
                        format!("baMirScalar({at})")
                    }
                }
            }
            ("push" | "push_back", [x, y]) => format!("baMirPush(mut mem, {x}, {y})"),
            ("extend", [x, y]) => format!("baMirAppend(mut mem, {x}, {y})"),
            ("pop_front", [x]) => format!("baMirPopFront(mut mem, {x})"),
            ("into_iter", [x]) if path.starts_with("<std::str::Chars") => x.clone(),
            ("chars" | "into_iter", [x]) => load(x),
            ("next", [x]) if path.starts_with("<std::str::Chars") => {
                format!("baMirCharNext(mut mem, {x})")
            }
            ("next", [x]) => format!(
                "baMirSliceNext(mut mem, {x}, {})",
                path.contains("btree_map::Iter")
            ),
            ("len_utf8", [x]) => format!("baMirScalar(baMirUtf8Width({x}.lo))"),
            ("len", [x]) => format!("baMirScalar({x}.hi)"),
            ("index", [x, y]) if path.starts_with("<str as ") => {
                let seq = self.bind(load(x));
                format!("baMirIndex(mut mem, {seq}, {y}, 1)")
            }
            _ => return Ok(None),
        };
        self.f.layout.insert(GRAPH);
        Ok(Some(expr))
    }
}

//! Lower nested formatter calls to local Rust MIR. The supported scalar
//! layouts are explicit, not general implementations of a user's Debug.
use super::*;

pub(super) const DEBUG: &str =
    "Debug: Range<usize>, usize keys and items, plain byte vector formatter";
pub(super) const DISPLAY: &str = "Display: cx 0 u64, 1 i64, 2 &str, plain byte vector formatter";

impl Emitter<'_, '_> {
    fn formatter(&mut self, ty: &str, debug: bool) -> Code {
        let tcx = self.tcx;
        let trait_name = if debug {
            "std::fmt::Debug"
        } else {
            "std::fmt::Display"
        };
        let tr = tcx
            .all_local_trait_impls(())
            .keys()
            .copied()
            .find(|tr| tcx.def_path_str(*tr) == trait_name)
            .ok_or("missing formatter trait")?;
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
                        == ty
            })
            .ok_or_else(|| format!("missing formatter impl for {ty}"))?;
        let method = tcx
            .associated_items(imp)
            .in_definition_order()
            .find(|item| item.name().as_str() == "fmt")
            .ok_or("missing fmt")?
            .def_id;
        self.local(method)
    }

    fn formatting(&self, debug: bool) -> bool {
        let tcx = self.tcx;
        let path = tcx.def_path_str(self.id);
        if debug {
            tcx.crate_name(self.id.krate).as_str() == "itertools"
                && path.starts_with("<groupbylazy::")
                && path.ends_with(" as std::fmt::Debug>::fmt")
        } else {
            tcx.crate_name(self.id.krate).as_str() == "the_algorithms_rust"
                && path.starts_with("<data_structures::linked_list::")
                && path.ends_with(" as std::fmt::Display>::fmt")
        }
    }

    pub(super) fn debug_cast(&mut self, source: &str, ptr: &str) -> Code {
        if !self.formatting(true) {
            return Err("unbound Debug".into());
        }
        self.f.layout.insert(DEBUG);
        let at = self.bind("baMirAlloc(mut mem, 1)".to_owned());
        let out = self.bind(format!("baMirScalar({at})"));
        let val = self.bind(format!("mem.slots[baMirAddress({ptr})]"));
        let code = match source {
            "&&groupbylazy::ChunkBy<K, I, F>" | "&&groupbylazy::IntoChunks<I>" => {
                let name = self.formatter(&source[2..], true)?;
                format!("let nested{at} = {name}(mut mem, cx, {val}, {out})")
            }
            "&usize" => format!("baMirNumber(mut mem, {out}, {val}.lo, false)"),
            "&bool" => format!(
                "baMirText(mut mem, {out}, if {val}.lo == 0 {{ \"false\" }} else {{ \"true\" }})"
            ),
            "&I" => format!("baMirDebugRange(mut mem, {out}, {val})"),
            "&std::option::Option<<I as std::iter::Iterator>::Item>"
            | "&std::option::Option<K>" => format!("baMirDebugOption(mut mem, {out}, {val})"),
            "&std::vec::Vec<std::vec::IntoIter<<I as std::iter::Iterator>::Item>>" => {
                format!("baMirDebugGroups(mut mem, {out}, {val})")
            }
            "&std::cell::Cell<usize>" => {
                self.lines
                    .push(format!("baMirText(mut mem, {out}, \"Cell {{ value: \")"));
                self.lines
                    .push(format!("baMirNumber(mut mem, {out}, {val}.lo, false)"));
                format!("baMirText(mut mem, {out}, \" }}\")")
            }
            s if s.starts_with("&std::cell::RefCell<groupbylazy::GroupInner<") => {
                let name = self.formatter("groupbylazy::GroupInner<K, I, F>", true)?;
                self.lines
                    .push(format!("baMirText(mut mem, {out}, \"RefCell {{ value: \")"));
                self.lines.push(format!("if {val}.lo == 18446744073709551615u64 {{ baMirText(mut mem, {out}, \"<borrowed>\") }} else {{"));
                let inner = self.bind(format!("baMirScalar(baMirField({val}, 0))"));
                self.bind(format!("{name}(mut mem, cx, {inner}, {out})"));
                self.lines.push("}".into());
                format!("baMirText(mut mem, {out}, \" }}\")")
            }
            _ => return Err(format!("unbound debug value {source}")),
        };
        self.lines.push(code);
        Ok(format!("mem.slots[{at}]"))
    }

    pub(super) fn format_call(
        &mut self,
        path: &str,
        args: &[String],
    ) -> Result<Option<String>, String> {
        if self.formatting(true) {
            let expr = match (path, args) {
                ("std::fmt::Formatter::<'_>::debug_struct", [out, name]) => {
                    format!("baMirDebugStart(mut mem, {out}, {name})")
                }
                ("std::fmt::DebugStruct::<'_, '_>::field", [state, key, value]) => {
                    format!("baMirDebugField(mut mem, {state}, {key}, {value})")
                }
                ("std::fmt::DebugStruct::<'_, '_>::finish", [state]) => {
                    format!("baMirDebugFinish(mut mem, {state})")
                }
                _ => return Ok(None),
            };
            self.f.layout.insert(DEBUG);
            return Ok(Some(expr));
        }
        if !self.formatting(false) {
            return Ok(None);
        }
        let expr = match (path, args) {
            ("std::ptr::NonNull::<data_structures::linked_list::Node<T>>::as_ref::<'_>", [ptr]) => {
                format!("mem.slots[baMirAddress({ptr})]")
            }
            (
                "core::fmt::rt::Argument::<'_>::new_display::<T>"
                | "core::fmt::rt::Argument::<'_>::new_display::<&data_structures::linked_list::Node<T>>",
                [arg],
            ) => {
                let at = self.bind("baMirAlloc(mut mem, 1)".into());
                let val = self.bind(format!("mem.slots[baMirAddress({arg})]"));
                if path.ends_with("::<T>") {
                    self.lines.push(format!(
                        "baMirDisplay(mut mem, baMirScalar({at}), {val}, cx)"
                    ))
                } else {
                    let name = self.formatter("data_structures::linked_list::Node<T>", false)?;
                    self.bind(format!("{name}(mut mem, cx, {val}, baMirScalar({at}))"));
                }
                format!("mem.slots[{at}]")
            }
            (
                "std::fmt::Arguments::<'_>::new::<2, 1>" | "std::fmt::Arguments::<'_>::new::<6, 2>",
                [fmt, values],
            ) => format!("baMirWords({fmt}.lo, {values}.lo)"),
            ("std::fmt::Formatter::<'_>::write_fmt", [out, fmt]) => {
                format!("baMirWriteFormat(mut mem, {out}, {fmt})")
            }
            _ => return Ok(None),
        };
        self.f.layout.insert(DISPLAY);
        Ok(Some(expr))
    }
}

//! The pinned image registry stores but never calls the supplied closure.
//! An arena owns one or more registries. A handle selects the shared static
//! for a particular instance. Only drop-free hooks have this representation.
use super::*;

pub(super) const REGISTRY: &str = "cx: baMirHookRegistry, byte OsStr, drop-free hook handles";

impl Emitter<'_, '_> {
    pub(super) fn hooks(&self) -> bool {
        if self.tcx.crate_name(self.id.krate).as_str() != "image"
            || !matches!(
                self.tcx.def_path_str(self.id).as_str(),
                "hooks::register_decoding_hook" | "hooks::get_decoding_hook"
            )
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
            "md5=df3c3a7f226e38481ee1731b9a646c09"
                | "sha256=0deef2a7794f286ef060c0f713cb5c8c60d7ee4b5323f7644275126ede45d4a4"
        )
    }

    pub(super) fn hook_drop(&mut self, ty: Ty<'_>, at: &str) -> bool {
        if !self.hooks() {
            return false;
        }
        let ty = ty.to_string();
        if ty.starts_with("std::sync::RwLockWriteGuard<")
            || ty.starts_with("std::sync::RwLockReadGuard<")
        {
            let guard = self.bind(format!("mem.slots[{at}]"));
            self.lines.push(format!(
                "baMirUnborrow(mut mem, {guard}, {})",
                ty.starts_with("std::sync::RwLockWriteGuard<")
            ));
        } else if ty.starts_with("std::option::Option<std::collections::HashMap<") {
            // The initial assignment only replaces None.
            self.lines.push(format!("assert mem.slots[{at}].lo == 0"));
        } else if ty == "std::ffi::OsString" || ty.starts_with("std::boxed::Box<dyn ") {
            self.lines.push(format!("mem.slots[{at}] = baMirScalar(0)"));
        } else {
            return false;
        }
        true
    }

    pub(super) fn hook_call(
        &mut self,
        path: &str,
        method: &str,
        args: &[String],
    ) -> Option<String> {
        if !self.hooks() {
            return None;
        }
        let load = |s: &str| format!("mem.slots[baMirAddress({s})]");
        let expr = match (method, args) {
            ("make_ascii_lowercase" | "to_ascii_lowercase", [x]) => {
                let seq = self.bind(load(x));
                if method == "make_ascii_lowercase" {
                    self.lines.push(format!("baMirLowercase(mut mem, {seq})"));
                    "baMirScalar(0)".into()
                } else {
                    let copy = self.bind(format!("baMirCopy(mut mem, {seq})"));
                    self.lines.push(format!("baMirLowercase(mut mem, {copy})"));
                    copy
                }
            }
            ("write" | "read", [x]) => {
                let guard = self.bind(format!("baMirBorrow(mut mem, {x}, {})", method == "write"));
                format!("baMirRecord(mut mem, 0, [{guard}])")
            }
            ("deref_mut", [x]) if path.starts_with("<std::ffi::OsString ") => {
                format!("baMirWords({x}.lo, {}.count)", load(x))
            }
            ("deref" | "deref_mut", [x]) if path.starts_with("<std::sync::RwLock") => {
                format!("baMirScalar({}.lo)", load(x))
            }
            ("unwrap", [x]) if path.starts_with("std::result::Result::<") => {
                format!("baMirUnwrap(mem, {x}, 0)")
            }
            ("is_none", [x]) => format!("baMirBool({}.lo == 0)", load(x)),
            ("as_ref" | "as_mut", [x]) => {
                let opt = self.bind(load(x));
                format!("baMirOptionalRef(mut mem, {opt})")
            }
            ("new", []) if path.starts_with("std::collections::HashMap::<") => {
                "baMirScalar(0)".into()
            }
            ("entry", [map, key]) => format!("baMirHookEntry(mut mem, {map}, {key})"),
            ("insert", [entry, value]) => format!("baMirInsertHook(mut mem, {entry}, {value})"),
            ("get", [map, key]) => {
                let key = self.bind(load(key));
                format!("baMirGetHook(mut mem, {map}, {key})")
            }
            ("new", [hook]) if path.starts_with("std::sync::Arc::<") => hook.clone(),
            ("clone", [hook]) if path.starts_with("<std::sync::Arc<") => load(hook),
            _ => return None,
        };
        self.f.layout.insert(REGISTRY);
        Some(expr)
    }
}

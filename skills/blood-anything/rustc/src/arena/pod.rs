//! Packed, little-endian channel slices for the two image casting helpers.
//! The Rust MIR chooses between borrowing, copying and reporting a bad length.
use super::*;

pub(super) const POD: &str =
    "packed channel bytes, cx: baMirPodContext(sample width, byte alignment offset)";

impl<'tcx> Emitter<'_, 'tcx> {
    pub(super) fn pod_owner(&self) -> bool {
        self.codec
            && matches!(
                self.tcx.def_path_str(self.id).as_str(),
                "codecs::avif::encoder::AvifEncoder::<W>::encode_as_img::cast_buffer"
                    | "codecs::tiff::u8_slice_as_pod"
                    | "codecs::tiff::u8_slice_as_pod::{closure#0}"
            )
            && std::env::var_os("BA_VERIFIED_BYTEMUCK").is_some()
    }

    pub(super) fn pod_call(
        &mut self,
        params: ty::GenericArgsRef<'tcx>,
        path: &str,
        method: &str,
        args: &[String],
    ) -> Result<Option<String>, String> {
        let expr = match (path, args) {
            (
                "bytemuck::try_cast_slice::<u8, P>" | "bytemuck::try_cast_slice::<u8, Channel>",
                [bytes],
            ) => format!("baMirTryPod(mut mem, cx, {bytes})"),
            ("bytemuck::pod_collect_to_vec::<u8, P>", [bytes]) => {
                format!("baMirCollectPod(mut mem, cx, {bytes})")
            }
            (s, [result, _])
                if method == "map"
                    && s.starts_with("std::result::Result::<&[P], bytemuck::PodCastError>")
                    && s.ends_with("::Borrowed}>") =>
            {
                format!("baMirBorrowPod(mut mem, {result})")
            }
            (s, [result, fun])
                if method == "or_else"
                    && s.starts_with(
                        "std::result::Result::<std::borrow::Cow<'_, [P]>, bytemuck::PodCastError>",
                    ) =>
            {
                let Some(ty) = params.types().last() else {
                    return Ok(None);
                };
                let ty::Closure(id, _) = *ty.kind() else {
                    return Ok(None);
                };
                let name = self.local(id)?;
                let env = if self.tcx.optimized_mir(id).local_decls[mir::Local::from_usize(1)]
                    .ty
                    .is_ref()
                {
                    self.borrow_env(fun)
                } else {
                    fun.clone()
                };
                format!(
                    "if {result}.lo == 0 {{ {result} }} else {{ {name}(mut mem, cx, {env}, baMirUnwrap(mem, {result}, 1)) }}"
                )
            }
            ("std::mem::size_of::<Channel>", []) => "baMirScalar(cx % 256)".into(),
            ("core::num::<impl usize>::is_multiple_of", [a, b]) => {
                format!("baMirBool({a}.lo % {b}.lo == 0)")
            }
            ("<Channel as num_traits::Zero>::zero", []) => "baMirScalar(0)".into(),
            ("std::vec::from_elem::<Channel>", [v, n]) => {
                format!("baMirRepeat(mut mem, {v}, {n}.lo * (cx % 256))")
            }
            ("std::vec::Vec::<Channel>::as_mut_slice", [x]) => {
                format!("baMirWords({x}.lo, mem.slots[baMirAddress({x})].count / (cx % 256))")
            }
            ("bytemuck::try_cast_slice_mut::<Channel, u8>", [x]) => {
                format!("baMirRecord(mut mem, 0, [baMirWords({x}.lo, {x}.hi * (cx % 256))])")
            }
            ("std::result::Result::<&mut [u8], bytemuck::PodCastError>::unwrap", [x]) => {
                format!("baMirUnwrap(mem, {x}, 0)")
            }
            ("core::slice::<impl [u8]>::copy_from_slice", [dest, src]) => {
                format!("baMirCopyPod(mut mem, {dest}, {src})")
            }
            ("core::fmt::rt::Argument::<'_>::new_debug::<bytemuck::PodCastError>", [ptr]) => {
                format!("mem.slots[baMirAddress({ptr})]")
            }
            (
                "std::fmt::Arguments::<'_>::new::<2, 1>"
                | "std::fmt::Arguments::<'_>::new::<51, 1>",
                [_, args],
            ) => {
                let tiff = path.ends_with("::<51, 1>");
                format!("baMirPodMessage(mut mem, {args}, {tiff})")
            }
            ("std::fmt::format" | "std::hint::must_use::<std::string::String>", [s]) => s.clone(),
            _ => return Ok(None),
        };
        self.f.layout.insert(POD);
        Ok(Some(expr))
    }
}

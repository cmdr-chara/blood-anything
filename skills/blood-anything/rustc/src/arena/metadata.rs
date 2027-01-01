//! Metadata bindings used by the pinned image reader. The ICC reader exposes
//! only the CICP fields consumed by Moxcms::parse_icc, never an opaque CMS.
use super::*;

pub(super) const META: &str =
    "EXIF orientation, RGB monitor ICC v2/v4 with XYZ PCS and CICP tag (moxcms 0.8.2)";

impl<'tcx> Emitter<'_, 'tcx> {
    pub(super) fn metadata_call(
        &mut self,
        owner: &str,
        path: &str,
        args: &[String],
    ) -> Result<Option<String>, String> {
        let applying = owner.contains("::apply_metdata");
        let parser =
            owner.ends_with("::parse_icc") && std::env::var_os("BA_VERIFIED_MOXCMS").is_some();
        let load = |s: &str| format!("mem.slots[baMirAddress({s})]");
        let expr = match (path, args) {
            ("metadata::cms_provider", []) if applying => self.borrow_env("baMirScalar(0)"),
            ("<dyn metadata::CmsProvider as metadata::CmsProvider>::parse_icc", [_, _])
                if applying =>
            {
                self.image_impl(
                    "<metadata::moxcms::Moxcms as metadata::CmsProvider>::parse_icc",
                    args,
                )?
            }
            ("moxcms::ColorProfile::new_from_slice", [input]) if parser => {
                format!("baMirIcc(mut mem, {input})")
            }
            ("std::result::Result::<moxcms::ColorProfile, moxcms::CmsError>::ok", [x])
                if parser =>
            {
                format!(
                    "if {x}.lo == 0 {{ baMirSome(mut mem, baMirUnwrap(mem, {x}, 0)) }} else {{ baMirScalar(0) }}"
                )
            }
            ("<metadata::cicp::Cicp as std::cmp::PartialEq>::ne", [a, b]) => {
                format!("baMirBool(baMirCicpDiffers(mem, {}, {}))", load(a), load(b))
            }
            ("std::option::Option::<metadata::Orientation>::is_none", [x]) if applying => {
                format!("baMirBool({}.lo == 0)", load(x))
            }
            ("<std::vec::Vec<u8> as std::ops::Deref>::deref", [x]) if applying => {
                format!("baMirWords({x}.lo, {}.count)", load(x))
            }
            ("metadata::Orientation::from_exif_chunk", [input]) if applying => {
                format!("baMirExif(mut mem, {input})")
            }
            ("images::dynimage::DynamicImage::apply_orientation", [ptr, orientation])
                if applying =>
            {
                format!("baMirOrient(mut mem, {ptr}, {orientation}.lo)")
            }
            ("std::mem::replace::<error::ImageError>", [ptr, value]) => {
                let old = self.bind(load(ptr));
                self.lines.push(format!("{} = {value}", load(ptr)));
                old
            }
            (
                "<str as std::string::ToString>::to_string"
                | "<std::vec::Vec<u8> as std::clone::Clone>::clone"
                | "<std::path::PathBuf as std::clone::Clone>::clone"
                | "<std::string::String as std::clone::Clone>::clone",
                [x],
            ) if owner.contains("::MetadataBlock")
                || owner.starts_with("error::")
                || owner.starts_with("<error::") =>
            {
                let value = self.bind(load(x));
                format!("baMirCopy(mut mem, {value})")
            }
            _ => return Ok(None),
        };
        self.f.layout.insert(META);
        Ok(Some(expr))
    }
}

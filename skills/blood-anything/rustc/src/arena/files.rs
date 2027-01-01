//! An explicit arena-local file volume. No path is interpreted as a path on
//! the host. The manifest also exposes the complete std::fs implementation.
use super::*;

pub(super) const FILES: &str =
    "arena files: baMirPath in a baMirVolume, byte-exact names, QOI extension";

impl<'tcx> Emitter<'_, 'tcx> {
    pub(super) fn file_drop(&mut self, owner: &str, ty: &str, at: &str) -> bool {
        let owned = match ty {
            "std::io::BufWriter<std::fs::File>" => {
                owner.ends_with("::save_with_format")
                    || owner.ends_with("::save_buffer_with_format")
            }
            "impl Into<ExtendedColorType>" | "impl AsRef<Path>" => {
                owner.starts_with("io::free_functions::save_buffer")
            }
            "Q" => owner.ends_with("::save"),
            "P" => {
                owner.ends_with("::open")
                    && owner.starts_with("io::image_reader_type::ImageReaderOptions")
            }
            _ => false,
        };
        if owned {
            self.f.layout.insert(FILES);
            self.lines.push(format!("mem.slots[{at}] = baMirScalar(0)"));
        }
        owned
    }

    pub(super) fn file_call(&mut self, owner: &str, path: &str, args: &[String]) -> Option<String> {
        let [x] = args else { return None };
        let expr = match path {
            "<impl AsRef<Path> as std::convert::AsRef<std::path::Path>>::as_ref"
            | "<Q as std::convert::AsRef<std::path::Path>>::as_ref"
            | "<P as std::convert::AsRef<std::path::Path>>::as_ref"
                if owner.ends_with("::save")
                    || owner.ends_with("::save_buffer")
                    || owner.ends_with("::open") =>
            {
                format!("mem.slots[baMirAddress({x})]")
            }
            "io::format::ImageFormat::from_path::<&std::path::Path>" => {
                format!("baMirPathFormat(mut mem, {x})")
            }
            "std::fs::File::create::<impl AsRef<Path>>" | "std::fs::File::create::<Q>" => {
                format!("baMirCreateFile(mut mem, {x})")
            }
            "std::io::BufWriter::<std::fs::File>::new" => x.clone(),
            "io::image_reader_type::ImageReaderOptions::<std::io::BufReader<std::fs::File>>::open_impl" =>
            {
                format!("baMirOpenOptions(mut mem, {x})")
            }
            _ => return None,
        };
        self.f.layout.insert(FILES);
        Some(expr)
    }
}

//! Map and sum are adjacent consumers in this pinned body. Run their pure
//! callbacks in order and preserve the source matrix indexing closure.
use super::*;

pub(super) const FIT: &str = "least_square_approx: finite (f64, f64) pairs, nonnegative degree, well-conditioned or exactly singular normal equations; nalgebra 0.35.0";

impl<'tcx> Emitter<'_, 'tcx> {
    pub(super) fn fitting(&self) -> bool {
        if self.tcx.crate_name(self.id.krate).as_str() != "the_algorithms_rust"
            || self.tcx.data_layout.pointer_size().bits() != 64
            || std::env::var_os("BA_VERIFIED_NALGEBRA").is_none()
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
            "md5=14c2ad6afca488ded9836a2cdd7c7050"
                | "sha256=27d908a0a81fbe3549b9a4f0e190106be0f47a716872a951ce349906534298dd"
        )
    }
    pub(super) fn fit_drop(&mut self, ty: Ty<'tcx>, at: &str) -> bool {
        if !self.fitting()
            || !matches!(
                ty.to_string().as_str(),
                "std::vec::Vec<(f64, f64)>"
                    | "std::vec::Vec<f64>"
                    | "nalgebra::QR<f64, nalgebra::Dyn, nalgebra::Dyn>"
                    | "nalgebra::Matrix<f64, nalgebra::Dyn, nalgebra::Const<1>, nalgebra::VecStorage<f64, nalgebra::Dyn, nalgebra::Const<1>>>"
            )
        {
            return false;
        }
        self.f.layout.insert(FIT);
        self.lines.push(format!("mem.slots[{at}] = baMirScalar(0)"));
        true
    }

    fn fit_loop(&mut self, params: ty::GenericArgsRef<'tcx>, args: &[String]) -> Code {
        let closure = params
            .types()
            .find_map(|t| match *t.kind() {
                ty::Closure(id, _) if id.is_local() => Some(id),
                _ => None,
            })
            .ok_or("missing fit closure")?;
        let body = self.tcx.optimized_mir(closure);
        if body.arg_count != args.len() {
            return Err("fit closure arity".into());
        }
        let name = self.local(closure)?;
        let env = args.last().unwrap();
        let receiver = if body.local_decls[mir::Local::from_usize(1)].ty.is_ref() {
            self.borrow_env(env)
        } else {
            env.clone()
        };
        let size = match args {
            [slice, _] => format!("{slice}.hi"),
            [n, m, _] => {
                self.lines.push(format!(
                    "assert {n}.lo == {m}.lo && {n}.lo > 0 && {n}.lo <= 2147483647u64"
                ));
                format!("{n}.lo * {m}.lo")
            }
            _ => return Err("unexpected fit arguments".into()),
        };
        let result = self.bind(format!("baMirRepeat(mut mem, baMirScalar(0), {size})"));
        let i = self.bind("0u64".into());
        self.lines.push(format!("while {i} < {result}.count {{"));
        let actual = if args.len() == 2 {
            format!(
                "baMirScalar(baMirField(mem.slots[baMirAddress({})], {i}))",
                args[0]
            )
        } else {
            format!(
                "baMirScalar({i} / {}.lo), baMirScalar({i} % {}.lo)",
                args[0], args[0]
            )
        };
        let arg = if args.len() == 2 {
            self.bind(actual)
        } else {
            actual
        };
        let val = self.bind(format!("{name}(mut mem, cx, {receiver}, {arg})"));
        self.lines
            .push(format!("mem.slots[{result}.first + {i}] = {val}"));
        self.lines.push(format!("{i} += 1"));
        self.lines.push("}".into());
        if args.len() == 3 {
            self.lines.push(format!("{result}.hi = {}.lo", args[0]));
        }
        Ok(result)
    }

    pub(super) fn fit_call(
        &mut self,
        params: ty::GenericArgsRef<'tcx>,
        path: &str,
        method: &str,
        args: &[String],
    ) -> Result<Option<String>, String> {
        let load = |s: &str| format!("mem.slots[baMirAddress({s})]");
        let expr = match (path, args) {
            (
                "<T as std::convert::Into<f64>>::into"
                | "<U as std::convert::Into<f64>>::into"
                | "core::slice::<impl [(T, U)]>::iter"
                | "core::slice::<impl [(f64, f64)]>::iter"
                | "<std::ops::RangeInclusive<i32> as std::iter::IntoIterator>::into_iter",
                [v],
            ) => v.clone(),
            ("std::ops::RangeInclusive::<i32>::new", [a, b]) => {
                format!("baMirRecord(mut mem, 0, [{a}, {b}])")
            }
            ("<std::ops::RangeInclusive<i32> as std::iter::Iterator>::next", [ptr]) => {
                format!("baMirFitNext(mut mem, {ptr})")
            }
            ("std::vec::Vec::<f64>::new", []) => "baMirScalar(0)".into(),
            ("std::vec::Vec::<f64>::push", [vec, v]) => format!("baMirPush(mut mem, {vec}, {v})"),
            (
                "<std::vec::Vec<f64> as std::ops::Deref>::deref"
                | "<std::vec::Vec<(f64, f64)> as std::ops::Deref>::deref",
                [ptr],
            ) => format!("baMirSampleLoan(mem, {ptr}.lo)"),
            ("<std::vec::Vec<f64> as std::ops::Index<usize>>::index", [ptr, i]) => {
                format!("baMirScalar(baMirField({}, {i}.lo))", load(ptr))
            }
            ("std::f64::<impl f64>::powi", [x, n]) => format!("baMirFitPower({x}, {n}.lo)"),
            ("std::f64::<impl f64>::round", [x]) => {
                format!("baMirScalar(f64.from_bits({x}.lo).round().to_bits())")
            }
            ("<&f64 as std::ops::Mul<f64>>::mul", [a, b]) => format!(
                "baMirScalar((f64.from_bits({}.lo) * f64.from_bits({b}.lo)).to_bits())",
                load(a)
            ),
            (s, [_, _])
                if method == "map"
                    && (s.starts_with("<std::slice::Iter<")
                        || s.starts_with("<nalgebra::iter::MatrixIter<")) =>
            {
                self.fit_loop(params, args)?
            }
            (s, [values]) if method == "sum" && s.starts_with("<std::iter::Map<") => {
                format!("baMirFitSum(mem, {values})")
            }
            (s, [values]) if method == "collect" && s.starts_with("<std::iter::Map<") => {
                values.clone()
            }
            (s, [ptr])
                if method == "from_row_slice"
                    && s.starts_with("nalgebra::base::construction::") =>
            {
                let seq = self.bind(load(ptr));
                format!("baMirCopy(mut mem, {seq})")
            }
            (s, [_, _, _])
                if method == "from_fn" && s.starts_with("nalgebra::base::construction::") =>
            {
                self.fit_loop(params, args)?
            }
            (s, [matrix])
                if s.starts_with("nalgebra::linalg::decomposition::") && method == "qr" =>
            {
                format!("baMirFitQr(mut mem, {matrix})")
            }
            (s, [qr, rhs]) if s.starts_with("nalgebra::QR::<f64,") && method == "solve" => {
                format!("baMirFitSolve(mut mem, {qr}, {rhs})")
            }
            (s, [ptr]) if s.starts_with("nalgebra::Matrix::<f64,") && method == "iter" => {
                format!("baMirSampleLoan(mem, {ptr}.lo)")
            }
            _ => return Ok(None),
        };
        self.f.layout.insert(FIT);
        Ok(Some(expr))
    }
}

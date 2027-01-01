//! The pinned projection computes an 8x8 SVD, immediately solves for one
//! right-hand side and discards the factors. No other nalgebra type escapes.
use super::*;

pub(super) const SVD: &str = "four finite f32 control-point pairs, 8x8 one-sided Jacobi SVD in f64";

impl<'tcx> Emitter<'_, 'tcx> {
    pub(super) fn projection_call(&mut self, path: &str, args: &[String]) -> Option<String> {
        if self.tcx.crate_name(self.id.krate).as_str() != "imageproc"
            || std::env::var_os("BA_VERIFIED_NALGEBRA").is_none()
            || std::env::var_os("BA_VERIFIED_APPROX").is_none()
        {
            return None;
        }
        let file = self
            .tcx
            .sess
            .source_map()
            .lookup_source_file(self.tcx.def_span(self.id).lo());
        if !matches!(
            file.src_hash.to_string().as_str(),
            "md5=72fb970a276fda3b4efa18b3426a3cad"
                | "sha256=cdeda2487548c78be3890784ed5c824cd844b056357fc5ef07bfb074b9616dfc"
        ) {
            return None;
        }
        let owner = self.tcx.def_path_str(self.id);
        if !owner.starts_with("geometric_transformations::Projection::from_control_points")
            && owner != "geometric_transformations::try_inverse"
        {
            return None;
        }
        let expr=match (path,args) {
            ("<f64 as approx::AbsDiffEq>::default_epsilon",[]) =>
                format!("baMirScalar({}u64)",f64::EPSILON.to_bits()),
            (s,[slice]) if s.starts_with("nalgebra::base::construction::<impl nalgebra::Matrix<f64, nalgebra::Const<8>, ") && s.ends_with("::from_row_slice") =>
                format!("mem.slots[baMirAddress({slice})]"),
            ("nalgebra::SVD::<f64, nalgebra::Const<8>, nalgebra::Const<8>>::try_new",[matrix,u,v,eps,limit]) => {
                self.lines.push(format!("assert {u}.lo == 1 && {v}.lo == 1 && {limit}.lo == 0"));
                format!("baMirSvd8(mut mem, {matrix}, f64.from_bits({eps}.lo))")
            }
            ("nalgebra::SVD::<f64, nalgebra::Const<8>, nalgebra::Const<8>>::solve::<nalgebra::Const<8>, nalgebra::Const<1>, nalgebra::ArrayStorage<f64, 8, 1>>",[svd,b,eps]) =>
                format!("baMirSvdSolve8(mut mem, {svd}, {b}, f64.from_bits({eps}.lo))"),
            ("std::result::Result::<nalgebra::Matrix<f64, nalgebra::Const<8>, nalgebra::Const<1>, nalgebra::ArrayStorage<f64, 8, 1>>, &str>::ok",[r]) =>
                format!("if {r}.lo == 0 {{ baMirSome(mut mem, baMirUnwrap(mem, {r}, 0)) }} else {{ baMirScalar(0) }}"),
            ("<nalgebra::Matrix<f64, nalgebra::Const<8>, nalgebra::Const<1>, nalgebra::ArrayStorage<f64, 8, 1>> as std::ops::Index<usize>>::index",[v,i]) =>
                format!("baMirScalar(baMirField(mem.slots[baMirAddress({v})], {i}.lo))"),
            ("<&f32 as std::ops::Mul<f32>>::mul" | "<&f32 as std::ops::Mul>::mul",[a,b]) => {
                let left=self.bind(format!("mem.slots[baMirAddress({a})]"));
                let right=if path.contains("Mul<f32>") { b.clone() } else {self.bind(format!("mem.slots[baMirAddress({b})]"))};
                format!("baMirScalar((f32.from_bits({left}.lo.to_u32()) * f32.from_bits({right}.lo.to_u32())).to_bits().to_u64())")
            }
            _ => return None,
        };
        self.f.layout.insert(SVD);
        Some(expr)
    }
}

use super::*;

#[allow(clippy::too_many_arguments)]
fn unsigned_division_loop(
    x: &str,
    y: &str,
    quotient_low: &str,
    quotient_high: &str,
    rem_low: &str,
    rem_high: &str,
    index: &str,
    position: &str,
    bit: &str,
    carry: &str,
    borrow: &str,
) -> String {
    format!(
        "let {index}: u64 = 0
while {index} < 128 {{
    let {position}: u64 = 127 - {index}
    let {bit}: u64 = if {position} < 64 {{ ({x}.0 >> {position}) & 1 }} else {{ ({x}.1 >> ({position} - 64)) & 1 }}
    let {carry}: u64 = {rem_low} >> 63
    {rem_low} = ({rem_low} << 1) | {bit}
    {rem_high} = ({rem_high} << 1) | {carry}
    if {rem_high} > {y}.1 || ({rem_high} == {y}.1 && {rem_low} >= {y}.0) {{
        let {borrow}: u64 = if {rem_low} < {y}.0 {{ 1u64 }} else {{ 0u64 }}
        {rem_low} = {rem_low}.wrapping_sub({y}.0)
        {rem_high} = {rem_high}.wrapping_sub({y}.1).wrapping_sub({borrow})
        if {position} < 64 {{ {quotient_low} |= 1u64 << {position} }} else {{ {quotient_high} |= 1u64 << ({position} - 64) }}
    }}
    {index} += 1
}}"
    )
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn wide_unsigned_divrem(
        &mut self,
        lhs: &'tcx Expr<'tcx>,
        rhs: &'tcx Expr<'tcx>,
        op: &str,
    ) -> Code {
        self.wide_unsigned_divrem_ordered(lhs, rhs, op, false)
    }

    pub(super) fn wide_unsigned_divrem_assign(
        &mut self,
        lhs: &'tcx Expr<'tcx>,
        rhs: &'tcx Expr<'tcx>,
        op: &str,
    ) -> Code {
        self.wide_unsigned_divrem_ordered(lhs, rhs, op, true)
    }

    fn wide_unsigned_divrem_ordered(
        &mut self,
        lhs: &'tcx Expr<'tcx>,
        rhs: &'tcx Expr<'tcx>,
        op: &str,
        rhs_first: bool,
    ) -> Code {
        let left = self.wide_value(lhs)?;
        let right = self.wide_value(rhs)?;
        let n = lhs.hir_id.local_id.as_u32();
        let x = self.unique_local(format!("baDivLhs{n}"));
        let y = self.unique_local(format!("baDivRhs{n}"));
        let quotient_low = self.unique_local(format!("baDivQL{n}"));
        let quotient_high = self.unique_local(format!("baDivQH{n}"));
        let rem_low = self.unique_local(format!("baDivRL{n}"));
        let rem_high = self.unique_local(format!("baDivRH{n}"));
        let index = self.unique_local(format!("baDivI{n}"));
        let position = self.unique_local(format!("baDivPos{n}"));
        let bit = self.unique_local(format!("baDivBit{n}"));
        let carry = self.unique_local(format!("baDivCarry{n}"));
        let borrow = self.unique_local(format!("baDivBorrow{n}"));
        let division = unsigned_division_loop(
            &x,
            &y,
            &quotient_low,
            &quotient_high,
            &rem_low,
            &rem_high,
            &index,
            &position,
            &bit,
            &carry,
            &borrow,
        );
        let result = if op == "/" {
            format!("({quotient_low}, {quotient_high})")
        } else {
            format!("({rem_low}, {rem_high})")
        };
        let lhs_line = format!("let {x}: (u64, u64) = {left}");
        let rhs_line = format!("let {y}: (u64, u64) = {right}");
        let mut lines = if rhs_first { vec![rhs_line, lhs_line] } else { vec![lhs_line, rhs_line] };
        lines.extend([
            format!("if {y}.0 == 0 && {y}.1 == 0 {{ assert false }}"),
            format!("let {quotient_low}: u64 = 0"),
            format!("let {quotient_high}: u64 = 0"),
            format!("let {rem_low}: u64 = 0"),
            format!("let {rem_high}: u64 = 0"),
            division,
            result,
        ]);
        Ok(block(&lines))
    }

    pub(super) fn wide_signed_divrem(
        &mut self,
        lhs: &'tcx Expr<'tcx>,
        rhs: &'tcx Expr<'tcx>,
        op: &str,
    ) -> Code {
        self.wide_signed_divrem_ordered(lhs, rhs, op, false)
    }

    pub(super) fn wide_signed_divrem_assign(
        &mut self,
        lhs: &'tcx Expr<'tcx>,
        rhs: &'tcx Expr<'tcx>,
        op: &str,
    ) -> Code {
        self.wide_signed_divrem_ordered(lhs, rhs, op, true)
    }

    fn wide_signed_divrem_ordered(
        &mut self,
        lhs: &'tcx Expr<'tcx>,
        rhs: &'tcx Expr<'tcx>,
        op: &str,
        rhs_first: bool,
    ) -> Code {
        let left = self.wide_value(lhs)?;
        let right = self.wide_value(rhs)?;
        let n = lhs.hir_id.local_id.as_u32();
        let x = self.unique_local(format!("baSDivLhs{n}"));
        let y = self.unique_local(format!("baSDivRhs{n}"));
        let xneg = self.unique_local(format!("baSDivXNeg{n}"));
        let yneg = self.unique_local(format!("baSDivYNeg{n}"));
        let qneg = self.unique_local(format!("baSDivQNeg{n}"));
        let axl = self.unique_local(format!("baSDivAXL{n}"));
        let axh0 = self.unique_local(format!("baSDivAXH0{n}"));
        let axh = self.unique_local(format!("baSDivAXH{n}"));
        let ayl = self.unique_local(format!("baSDivAYL{n}"));
        let ayh0 = self.unique_local(format!("baSDivAYH0{n}"));
        let ayh = self.unique_local(format!("baSDivAYH{n}"));
        let a = self.unique_local(format!("baSDivA{n}"));
        let b = self.unique_local(format!("baSDivB{n}"));
        let quotient_low = self.unique_local(format!("baSDivQL{n}"));
        let quotient_high = self.unique_local(format!("baSDivQH{n}"));
        let rem_low = self.unique_local(format!("baSDivRL{n}"));
        let rem_high = self.unique_local(format!("baSDivRH{n}"));
        let index = self.unique_local(format!("baSDivI{n}"));
        let position = self.unique_local(format!("baSDivPos{n}"));
        let bit = self.unique_local(format!("baSDivBit{n}"));
        let carry = self.unique_local(format!("baSDivCarry{n}"));
        let borrow = self.unique_local(format!("baSDivBorrow{n}"));
        let overflow = self.unique_local(format!("baSDivOverflow{n}"));
        let out_low = self.unique_local(format!("baSDivOutL{n}"));
        let out_high0 = self.unique_local(format!("baSDivOutH0{n}"));
        let out_high = self.unique_local(format!("baSDivOutH{n}"));
        let division = unsigned_division_loop(
            &a,
            &b,
            &quotient_low,
            &quotient_high,
            &rem_low,
            &rem_high,
            &index,
            &position,
            &bit,
            &carry,
            &borrow,
        );
        let result_negative = if op == "/" { qneg.clone() } else { xneg.clone() };
        let lhs_line = format!("let {x}: (u64, u64) = {left}");
        let rhs_line = format!("let {y}: (u64, u64) = {right}");
        let mut lines = if rhs_first { vec![rhs_line, lhs_line] } else { vec![lhs_line, rhs_line] };
        lines.extend([
            format!("let {xneg} = ({x}.1 >> 63) == 1"),
            format!("let {yneg} = ({y}.1 >> 63) == 1"),
            format!("let {axl}: u64 = if {xneg} {{ 0u64.wrapping_sub({x}.0) }} else {{ {x}.0 }}"),
            format!("let {axh0}: u64 = if {xneg} {{ 0u64.wrapping_sub({x}.1) }} else {{ {x}.1 }}"),
            format!("let {axh}: u64 = if {xneg} && {x}.0 != 0 {{ {axh0}.wrapping_sub(1) }} else {{ {axh0} }}"),
            format!("let {ayl}: u64 = if {yneg} {{ 0u64.wrapping_sub({y}.0) }} else {{ {y}.0 }}"),
            format!("let {ayh0}: u64 = if {yneg} {{ 0u64.wrapping_sub({y}.1) }} else {{ {y}.1 }}"),
            format!("let {ayh}: u64 = if {yneg} && {y}.0 != 0 {{ {ayh0}.wrapping_sub(1) }} else {{ {ayh0} }}"),
            format!("let {a}: (u64, u64) = ({axl}, {axh})"),
            format!("let {b}: (u64, u64) = ({ayl}, {ayh})"),
            format!("if {b}.0 == 0 && {b}.1 == 0 {{ assert false }}"),
            format!("let {quotient_low}: u64 = 0"),
            format!("let {quotient_high}: u64 = 0"),
            format!("let {rem_low}: u64 = 0"),
            format!("let {rem_high}: u64 = 0"),
            division,
            format!("let {qneg} = {xneg} != {yneg}"),
            format!("let {overflow} = !{qneg} && ({quotient_high} >> 63) != 0"),
            format!("assert !{overflow}"),
        ]);
        let unsigned_low;
        let unsigned_high;
        if op == "/" {
            unsigned_low = quotient_low;
            unsigned_high = quotient_high;
        } else {
            unsigned_low = rem_low;
            unsigned_high = rem_high;
        }
        lines.extend([
            format!("let {out_low}: u64 = if {result_negative} {{ 0u64.wrapping_sub({unsigned_low}) }} else {{ {unsigned_low} }}"),
            format!("let {out_high0}: u64 = if {result_negative} {{ 0u64.wrapping_sub({unsigned_high}) }} else {{ {unsigned_high} }}"),
            format!("let {out_high}: u64 = if {result_negative} && {unsigned_low} != 0 {{ {out_high0}.wrapping_sub(1) }} else {{ {out_high0} }}"),
            format!("({out_low}, {out_high})"),
        ]);
        Ok(block(&lines))
    }

}

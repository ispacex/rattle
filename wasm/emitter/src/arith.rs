// SPDX-License-Identifier: Apache-2.0
// Added in the ispacex/rattle fork; not part of the upstream release.

//! Arithmetic on the values that are on WebAssembly's stack. Its meaning is that of
//! rattle/compiler/interpreter/src/language, where a `Strict` operation that overflows is undefined.

use crate::emit::{At, Emitter};
use crate::mir::*;
use crate::program::{Rep, rep_of};
use crate::types::int_width;
use crate::wasm::V;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Kind {
    pub rep: Rep,
    pub bits: u32,
    pub signed: bool,
}

impl Kind {
    pub fn of(ty: Ty) -> Kind {
        let (bits, signed) = match ty {
            Ty::Unit => (0, false),
            Ty::Bool => (1, false),
            Ty::Usize | Ty::RawPointer | Ty::NonNull => (64, false),
            Ty::Isize => (64, true),
            Ty::Int(it) => (int_width(it), it as u8 >= IntTy::I8 as u8),
            Ty::Float(Format::Binary32) | Ty::MaybeNan(Format::Binary32) => (32, true),
            Ty::Float(Format::Binary64) | Ty::MaybeNan(Format::Binary64) => (64, true),
            Ty::Term(_) => unreachable!(),
        };
        Kind { rep: rep_of(ty), bits, signed }
    }
    fn is_float(self) -> bool {
        matches!(self.rep, Rep::F32 | Rep::F64)
    }
    fn prefix(self) -> &'static str {
        match self.rep {
            Rep::I32 => "i32",
            Rep::F32 => "f32",
            Rep::F64 => "f64",
            _ => "i64",
        }
    }
    /// The least and greatest, as the low bits of a number.
    fn least(self) -> u128 {
        if self.signed { u128::MAX << (self.bits - 1) } else { 0 }
    }
    fn greatest(self) -> u128 {
        let all = if self.bits == 128 { u128::MAX } else { (1 << self.bits) - 1 };
        if self.signed { all >> 1 } else { all }
    }
}

const U128: Ty = Ty::Int(IntTy::U128);

impl Emitter<'_> {
    fn op(&mut self, kind: Kind, op: &str) {
        self.code.op(&format!("{}.{op}", kind.prefix()))
    }

    fn signed_op(&mut self, kind: Kind, op: &str) {
        self.code.op(&format!("{}.{op}_{}", kind.prefix(), if kind.signed { "s" } else { "u" }))
    }

    /// Pushes a number of this kind from its low bits.
    fn literal(&mut self, kind: Kind, bits: u128) {
        match kind.rep {
            Rep::I32 => self.code.i32(bits as i32),
            Rep::I64 => self.code.i64(bits as i64),
            _ => {
                self.code.i64(bits as i64);
                self.code.i64((bits >> 64) as i64)
            }
        }
    }

    /// Cuts an `i32` to a small integer's bits, and extends it again.
    fn normalize(&mut self, kind: Kind) {
        match (kind.rep, kind.bits, kind.signed) {
            (Rep::I32, 8, true) => self.code.op("i32.extend8_s"),
            (Rep::I32, 16, true) => self.code.op("i32.extend16_s"),
            (Rep::I32, bits, false) if bits < 32 => {
                self.code.i32((1 << bits) - 1);
                self.code.op("i32.and")
            }
            _ => {}
        }
    }

    /// Cuts a small signed integer's extension off.
    fn as_unsigned(&mut self, kind: Kind) {
        self.normalize(Kind { signed: false, ..kind })
    }

    fn widen(&mut self, kind: Kind) {
        if kind.rep == Rep::I32 {
            self.code.op(if kind.signed { "i64.extend_i32_s" } else { "i64.extend_i32_u" })
        }
    }

    // ---- Comparisons

    /// Compares by `eq`, `ne`, `lt`, `le`, `gt` or `ge`.
    pub fn compare(&mut self, kind: Kind, op: &str) {
        if kind.is_float() || matches!(kind.rep, Rep::I32 | Rep::I64) {
            return if kind.is_float() || matches!(op, "eq" | "ne") {
                self.op(kind, op)
            } else {
                self.signed_op(kind, op)
            };
        }
        if kind.rep == Rep::None {
            return self.code.i32(matches!(op, "eq" | "le" | "ge") as i32);
        }
        let b = self.save(Rep::I128);
        let a = self.save(Rep::I128);
        match op {
            "eq" | "ne" => {
                self.get_all(&[a[0], b[0]]);
                self.code.op("i64.xor");
                self.get_all(&[a[1], b[1]]);
                self.code.ops("i64.xor i64.or i64.eqz");
                if op == "ne" {
                    self.code.op("i32.eqz")
                }
            }
            _ => {
                self.get_all(&[a[0], b[0]]);
                self.code.op(&format!("i64.{op}_u"));
                self.get_all(&[a[1], b[1]]);
                self.code.op(&format!("i64.{}_{}", &op[..2], if kind.signed { "s" } else { "u" }));
                self.get_all(&[a[1], b[1]]);
                self.code.ops("i64.eq select")
            }
        }
    }

    // ---- Binary operations

    /// `other` is the second operand's type, which differs for shifts.
    pub fn binary(&mut self, op: BinaryOp, ty: Ty, other: Ty) {
        let kind = Kind::of(ty);
        let comparison = match op {
            BinaryOp::Eq => "eq",
            BinaryOp::Ne => "ne",
            BinaryOp::Lt => "lt",
            BinaryOp::Le => "le",
            BinaryOp::Gt => "gt",
            BinaryOp::Ge => "ge",
            BinaryOp::ThreeWay => {
                let b = self.save(kind.rep);
                let a = self.save(kind.rep);
                self.get_all(&a);
                self.get_all(&b);
                self.compare(kind, "gt");
                self.get_all(&a);
                self.get_all(&b);
                self.compare(kind, "lt");
                return self.code.op("i32.sub");
            }
            _ if kind.is_float() => return self.float_binary(op, kind),
            _ if kind.rep == Rep::I128 => return self.wide_binary(op, kind, other),
            _ => return self.int_binary(op, kind, other),
        };
        self.compare(kind, comparison)
    }

    fn float_binary(&mut self, op: BinaryOp, kind: Kind) {
        match op {
            BinaryOp::Add(_) => self.op(kind, "add"),
            BinaryOp::Sub(_) => self.op(kind, "sub"),
            BinaryOp::Mul(_) => self.op(kind, "mul"),
            BinaryOp::Div(_) => self.op(kind, "div"),
            BinaryOp::CopySign => self.op(kind, "copysign"),
            BinaryOp::Min(_) | BinaryOp::Max(_) => {
                let y = self.save(kind.rep)[0];
                let x = self.save(kind.rep)[0];
                self.get_all(&[y, x, x, x]);
                self.op(kind, "ne");
                self.get_all(&[y, x]);
                self.op(kind, if matches!(op, BinaryOp::Min(_)) { "lt" } else { "gt" });
                self.code.ops("i32.or select")
            }
            // These give NaN if either is, and -0 is less than 0, as in WebAssembly.
            BinaryOp::Minimum(_) | BinaryOp::Maximum(_) => {
                let y = self.save(kind.rep)[0];
                let x = self.save(kind.rep)[0];
                self.get_all(&[x, y]);
                self.op(kind, if matches!(op, BinaryOp::Minimum(_)) { "min" } else { "max" });
            }
            BinaryOp::Rem(_) => {
                if kind.rep == Rep::F32 {
                    let y = self.save(kind.rep)[0];
                    self.code.op("f64.promote_f32");
                    self.code.get(y);
                    self.code.op("f64.promote_f32");
                }
                self.code.call(crate::runtime::FMOD);
                if kind.rep == Rep::F32 {
                    self.code.op("f32.demote_f64")
                }
            }
            _ => self.missing(&format!("{op:?} of floats")),
        }
    }

    fn shift_amount(&mut self, kind: Kind, other: Ty) {
        let from = Kind::of(other);
        match (from.rep, kind.rep) {
            (Rep::I128, _) => {
                self.code.op("drop");
                if kind.rep == Rep::I32 {
                    self.code.op("i32.wrap_i64")
                }
            }
            (Rep::I32, Rep::I64 | Rep::I128) => self.widen(from),
            (Rep::I64, Rep::I32) => self.code.op("i32.wrap_i64"),
            _ => {}
        }
        // WebAssembly itself takes a shift of 32 or 64 bits by the remainder.
        if kind.bits < 32 {
            self.code.i32(kind.bits as i32 - 1);
            self.code.op("i32.and")
        }
    }

    fn int_binary(&mut self, op: BinaryOp, kind: Kind, other: Ty) {
        let small = kind.rep == Rep::I32;
        match op {
            BinaryOp::Add(Mode::Saturating) | BinaryOp::Sub(Mode::Saturating) | BinaryOp::Mul(Mode::Saturating) => {
                return self.saturating(op, kind);
            }
            BinaryOp::Add(_) => self.op(kind, "add"),
            BinaryOp::Sub(_) => self.op(kind, "sub"),
            BinaryOp::Mul(_) => self.op(kind, "mul"),
            BinaryOp::Div(mode) => {
                if kind.signed && mode != Mode::Strict {
                    let b = self.save(kind.rep)[0];
                    let a = self.save(kind.rep)[0];
                    // Dividing by -1 is negating, and WebAssembly's own division would trap for the least.
                    let one = u128::MAX;
                    if mode == Mode::Saturating {
                        self.literal(kind, kind.greatest());
                        self.literal(kind, 0);
                        self.code.get(a);
                        self.op(kind, "sub");
                        self.code.get(a);
                        self.literal(kind, kind.least());
                        self.op(kind, "eq");
                        self.code.op("select");
                    } else {
                        self.literal(kind, 0);
                        self.code.get(a);
                        self.op(kind, "sub");
                    }
                    self.code.get(a);
                    self.literal(kind, 1);
                    self.code.get(b);
                    self.code.get(b);
                    self.literal(kind, one);
                    self.op(kind, "eq");
                    self.code.op("select");
                    self.op(kind, "div_s");
                    self.code.get(b);
                    self.literal(kind, one);
                    self.op(kind, "eq");
                    self.code.op("select")
                } else {
                    self.signed_op(kind, "div")
                }
            }
            BinaryOp::Rem(_) => self.signed_op(kind, "rem"),
            BinaryOp::Min(_) | BinaryOp::Max(_) => {
                let b = self.save(kind.rep)[0];
                let a = self.save(kind.rep)[0];
                self.get_all(&[a, b, a, b]);
                self.signed_op(kind, if matches!(op, BinaryOp::Min(_)) { "lt" } else { "gt" });
                return self.code.op("select");
            }
            BinaryOp::BitAnd => return self.op(kind, "and"),
            BinaryOp::BitOr => return self.op(kind, "or"),
            BinaryOp::BitXor => return self.op(kind, "xor"),
            BinaryOp::BitNand => {
                self.op(kind, "and");
                self.literal(kind, u128::MAX);
                self.op(kind, "xor")
            }
            BinaryOp::Shl(_) => {
                self.shift_amount(kind, other);
                self.op(kind, "shl")
            }
            BinaryOp::Shr(_) => {
                self.shift_amount(kind, other);
                self.signed_op(kind, "shr")
            }
            BinaryOp::RotateLeft | BinaryOp::RotateRight => {
                self.shift_amount(kind, other);
                let left = op == BinaryOp::RotateLeft;
                if kind.bits >= 32 {
                    return self.op(kind, if left { "rotl" } else { "rotr" });
                }
                let n = self.save(kind.rep)[0];
                self.as_unsigned(kind);
                // Two copies next to each other, so that what leaves one comes from the other.
                let a = self.save(kind.rep)[0];
                self.code.get(a);
                self.code.i32(kind.bits as i32);
                self.code.op("i32.shl");
                self.code.get(a);
                self.code.op("i32.or");
                if left {
                    self.code.i32(kind.bits as i32);
                    self.code.get(n);
                    self.code.op("i32.sub")
                } else {
                    self.code.get(n)
                }
                self.code.op("i32.shr_u")
            }
            BinaryOp::BitDeposit | BinaryOp::BitExtract | BinaryOp::CarrylessMul => {
                if small {
                    let b = self.save(Rep::I32)[0];
                    self.as_unsigned(kind);
                    self.code.op("i64.extend_i32_u");
                    self.code.get(b);
                    self.as_unsigned(kind);
                    self.code.op("i64.extend_i32_u")
                }
                match op {
                    BinaryOp::BitDeposit => self.call("deposit"),
                    BinaryOp::BitExtract => self.call("extract"),
                    _ => {
                        self.call("carryless");
                        self.code.op("drop")
                    }
                }
                if small {
                    self.code.op("i32.wrap_i64")
                }
            }
            _ => return self.missing(&format!("{op:?} of integers")),
        }
        self.normalize(kind)
    }

    fn saturating(&mut self, op: BinaryOp, kind: Kind) {
        let b = self.save(kind.rep)[0];
        let a = self.save(kind.rep)[0];
        let name = match op {
            BinaryOp::Add(_) => "add",
            BinaryOp::Sub(_) => "sub",
            _ => "mul",
        };
        if kind.rep == Rep::I32 {
            self.code.get(a);
            self.widen(kind);
            self.code.get(b);
            self.widen(kind);
            self.code.op(&format!("i64.{name}"));
            // A product of unsigned numbers may need all 64 bits, and no other result is that large.
            let is_product = name == "mul" && !kind.signed;
            let r = self.save(Rep::I64)[0];
            if !is_product {
                self.code.get(r);
                self.code.i64(kind.least() as i64);
                self.code.get(r);
                self.code.i64(kind.least() as i64);
                self.code.ops("i64.gt_s select");
                self.code.set(r);
            }
            self.code.get(r);
            self.code.i64(kind.greatest() as i64);
            self.code.get(r);
            self.code.i64(kind.greatest() as i64);
            self.code.ops(if is_product { "i64.lt_u select" } else { "i64.lt_s select" });
            return self.code.op("i32.wrap_i64");
        }
        let (value, over) = self.checked_64(name, kind, a, b, None);
        // The limit on the side that the true result is on.
        if !kind.signed {
            self.code.i64(if name == "sub" { 0 } else { -1 })
        } else {
            self.code.get(a);
            if name == "mul" {
                self.code.get(b);
                self.code.op("i64.xor")
            }
            self.code.i64(63);
            self.code.op("i64.shr_s");
            self.code.i64(i64::MAX);
            self.code.op("i64.xor")
        }
        self.code.get(value);
        self.code.get(over);
        self.code.op("select")
    }

    /// The wrapped result and whether it overflowed, for 64 bits.
    fn checked_64(&mut self, name: &str, kind: Kind, a: u32, b: u32, carry: Option<u32>) -> (u32, u32) {
        let (value, over) = (self.temp(V::I64), self.temp(V::I32));
        if name == "mul" {
            self.get_all(&[a, b]);
            self.call(if kind.signed { "mul_wide_s" } else { "mul_wide_u" });
            let high = self.save(Rep::I64)[0];
            self.code.set(value);
            self.code.get(high);
            if kind.signed {
                self.code.get(value);
                self.code.i64(63);
                self.code.ops("i64.shr_s i64.ne")
            } else {
                self.code.i64(0);
                self.code.op("i64.ne")
            }
            self.code.set(over);
            return (value, over);
        }
        self.get_all(&[a, b]);
        self.code.op(&format!("i64.{name}"));
        self.code.set(value);
        if !kind.signed {
            if name == "add" { self.get_all(&[value, a]) } else { self.get_all(&[a, b]) }
            self.code.op("i64.lt_u");
            self.code.set(over);
        }
        if let Some(carry) = carry {
            let before = self.temp(V::I64);
            self.code.get(value);
            self.code.tee(before);
            self.code.get(carry);
            self.code.op("i64.extend_i32_u");
            self.code.op(&format!("i64.{name}"));
            self.code.set(value);
            if !kind.signed {
                if name == "add" { self.get_all(&[value, before]) } else { self.get_all(&[before, value]) }
                self.code.op("i64.lt_u");
                self.code.get(over);
                self.code.op("i32.or");
                self.code.set(over)
            }
        }
        if kind.signed {
            self.code.get(a);
            self.code.get(value);
            self.code.op("i64.xor");
            if name == "add" { self.get_all(&[b, value]) } else { self.get_all(&[a, b]) }
            self.code.ops("i64.xor i64.and");
            self.code.i64(0);
            self.code.op("i64.lt_s");
            self.code.set(over)
        }
        (value, over)
    }

    fn wide_binary(&mut self, op: BinaryOp, kind: Kind, other: Ty) {
        match op {
            BinaryOp::Shl(_) | BinaryOp::Shr(_) => {
                self.shift_amount(kind, other);
                return self.call(match op {
                    BinaryOp::Shl(_) => "shl_128",
                    _ if kind.signed => "shr_s128",
                    _ => "shr_u128",
                });
            }
            BinaryOp::RotateLeft | BinaryOp::RotateRight => {
                self.shift_amount(kind, other);
                let n = self.save(Rep::I64)[0];
                let a = self.save(Rep::I128);
                let left = op == BinaryOp::RotateLeft;
                self.get_all(&[a[0], a[1], n]);
                self.call(if left { "shl_128" } else { "shr_u128" });
                let first = self.save(Rep::I128);
                // Shifting by the rest, which for none is by all 128 and so by none again.
                self.get_all(&a);
                self.code.i64(128);
                self.code.get(n);
                self.code.op("i64.sub");
                self.call(if left { "shr_u128" } else { "shl_128" });
                let second = self.save(Rep::I128);
                self.get_all(&[first[0], second[0]]);
                self.code.op("i64.or");
                self.get_all(&[first[1], second[1]]);
                return self.code.op("i64.or");
            }
            BinaryOp::Mul(Mode::Strict | Mode::Wrapping) => return self.call("mul_128"),
            BinaryOp::Div(mode) => {
                if mode == Mode::Saturating && kind.signed {
                    return self.missing("a saturating division of 128 bits");
                }
                self.call(if kind.signed { "div_rem_s128" } else { "div_rem_u128" });
                return self.code.ops("drop drop");
            }
            BinaryOp::Rem(_) => {
                self.call(if kind.signed { "div_rem_s128" } else { "div_rem_u128" });
                let rest = self.save(Rep::I128);
                self.code.ops("drop drop");
                return self.get_all(&rest);
            }
            _ => {}
        }
        let b = self.save(Rep::I128);
        let a = self.save(Rep::I128);
        let each = |it: &mut Self, name: &str| {
            for i in 0..2 {
                it.get_all(&[a[i], b[i]]);
                it.code.op(name);
            }
        };
        match op {
            BinaryOp::BitAnd => each(self, "i64.and"),
            BinaryOp::BitOr => each(self, "i64.or"),
            BinaryOp::BitXor => each(self, "i64.xor"),
            BinaryOp::BitNand => {
                each(self, "i64.and");
                self.complement()
            }
            BinaryOp::Add(Mode::Strict | Mode::Wrapping) | BinaryOp::Sub(Mode::Strict | Mode::Wrapping) => {
                let (value, _) = self.checked_128(matches!(op, BinaryOp::Add(_)), kind, &a, &b, None);
                self.get_all(&value)
            }
            BinaryOp::Add(_) | BinaryOp::Sub(_) | BinaryOp::Mul(_) => {
                let (value, over) = match op {
                    BinaryOp::Mul(_) => self.checked_product(kind, &a, &b),
                    _ => self.checked_128(matches!(op, BinaryOp::Add(_)), kind, &a, &b, None),
                };
                let limit = if !kind.signed {
                    self.code.i64(if matches!(op, BinaryOp::Sub(_)) { 0 } else { -1 });
                    let it = self.save(Rep::I64)[0];
                    [it, it]
                } else {
                    self.code.get(a[1]);
                    if let BinaryOp::Mul(_) = op {
                        self.code.get(b[1]);
                        self.code.op("i64.xor")
                    }
                    self.code.i64(63);
                    self.code.ops("i64.shr_s");
                    self.code.i64(-1);
                    self.code.op("i64.xor");
                    let low = self.save(Rep::I64)[0];
                    self.code.get(low);
                    self.code.i64(i64::MIN);
                    self.code.op("i64.xor");
                    [low, self.save(Rep::I64)[0]]
                };
                for i in 0..2 {
                    self.get_all(&[limit[i], value[i], over]);
                    self.code.op("select")
                }
            }
            BinaryOp::Min(_) | BinaryOp::Max(_) => {
                self.get_all(&a);
                self.get_all(&b);
                self.compare(kind, if matches!(op, BinaryOp::Min(_)) { "lt" } else { "gt" });
                let first = self.save(Rep::I32)[0];
                for i in 0..2 {
                    self.get_all(&[a[i], b[i], first]);
                    self.code.op("select")
                }
            }
            _ => self.missing(&format!("{op:?} of 128 bits")),
        }
    }

    fn complement(&mut self) {
        let a = self.save(Rep::I128);
        for it in a {
            self.code.get(it);
            self.code.i64(-1);
            self.code.op("i64.xor")
        }
    }

    fn checked_product(&mut self, kind: Kind, a: &[u32], b: &[u32]) -> (Vec<u32>, u32) {
        self.get_all(a);
        self.get_all(b);
        self.call(if kind.signed { "mul_over_s128" } else { "mul_over_u128" });
        let over = self.save(Rep::I32)[0];
        (self.save(Rep::I128), over)
    }

    fn checked_128(&mut self, adds: bool, kind: Kind, a: &[u32], b: &[u32], carry: Option<u32>) -> (Vec<u32>, u32) {
        let word = Kind { rep: Rep::I64, bits: 64, signed: false };
        let name = if adds { "add" } else { "sub" };
        let (low, carried) = self.checked_64(name, word, a[0], b[0], carry);
        let (high, over) =
            self.checked_64(name, Kind { signed: kind.signed, ..word }, a[1], b[1], Some(carried));
        (vec![low, high], over)
    }

    // ---- Results that keep what overflows

    pub fn wide(&mut self, op: WideOp, ty: Ty, sources: &[Operand], first: At, second: At) {
        let kind = Kind::of(ty);
        self.push(sources[0]);
        let a = self.save(kind.rep);
        self.push(sources[1]);
        let b = self.save(kind.rep);
        let unsigned = match ty {
            Ty::Int(it) if kind.signed => Ty::Int(match it {
                IntTy::I8 => IntTy::U8,
                IntTy::I16 => IntTy::U16,
                IntTy::I32 => IntTy::U32,
                IntTy::I64 => IntTy::U64,
                _ => IntTy::U128,
            }),
            _ => ty,
        };
        if let WideOp::WideningMul | WideOp::WideningCarrylessMul = op {
            let more: Vec<Vec<u32>> = sources[2..]
                .iter()
                .map(|it| {
                    self.push(*it);
                    self.save(kind.rep)
                })
                .collect();
            if kind.rep == Rep::I128 {
                return self.missing("a product of 256 bits");
            }
            if kind.rep == Rep::I32 {
                let widened = |it: &mut Self, local: u32| {
                    it.code.get(local);
                    if op == WideOp::WideningCarrylessMul {
                        it.as_unsigned(kind);
                        it.code.op("i64.extend_i32_u")
                    } else {
                        it.widen(kind)
                    }
                };
                widened(self, a[0]);
                widened(self, b[0]);
                if op == WideOp::WideningMul {
                    self.code.op("i64.mul");
                    for it in more {
                        widened(self, it[0]);
                        self.code.op("i64.add")
                    }
                } else {
                    self.call("carryless");
                    self.code.op("drop")
                }
                let r = self.save(Rep::I64)[0];
                self.code.get(r);
                self.code.op("i32.wrap_i64");
                self.as_unsigned(kind);
                self.store(unsigned, first);
                self.code.get(r);
                self.code.i64(kind.bits as i64);
                self.code.ops("i64.shr_u i32.wrap_i64");
                self.normalize(kind);
                return self.store(ty, second);
            }
            self.get_all(&[a[0], b[0]]);
            self.call(match op {
                WideOp::WideningCarrylessMul => "carryless",
                _ if kind.signed => "mul_wide_s",
                _ => "mul_wide_u",
            });
            for it in more {
                // Adds with its sign, which reaches the high half.
                let sum = self.save(Rep::I128);
                self.code.get(it[0]);
                if kind.signed {
                    self.code.get(it[0]);
                    self.code.i64(63);
                    self.code.op("i64.shr_s")
                } else {
                    self.code.i64(0)
                }
                let more = self.save(Rep::I128);
                let (sum, _) = self.checked_128(true, Kind::of(U128), &sum, &more, None);
                self.get_all(&sum)
            }
            let r = self.save(Rep::I128);
            self.code.get(r[0]);
            self.store(unsigned, first);
            self.code.get(r[1]);
            return self.store(ty, second);
        }
        let carry = sources.get(2).map(|it| {
            self.push(*it);
            self.save(Rep::I32)[0]
        });
        let name = match op {
            WideOp::OverflowingAdd => "add",
            WideOp::OverflowingSub => "sub",
            _ => "mul",
        };
        let (value, over) = match kind.rep {
            Rep::I32 => {
                self.code.get(a[0]);
                self.widen(kind);
                self.code.get(b[0]);
                self.widen(kind);
                self.code.op(&format!("i64.{name}"));
                if let Some(carry) = carry {
                    self.code.get(carry);
                    self.code.op("i64.extend_i32_u");
                    self.code.op(&format!("i64.{name}"))
                }
                let r = self.save(Rep::I64)[0];
                self.code.get(r);
                self.code.op("i32.wrap_i64");
                self.normalize(kind);
                let value = self.save(Rep::I32)[0];
                self.code.get(value);
                self.widen(kind);
                self.code.get(r);
                self.code.op("i64.ne");
                (vec![value], self.save(Rep::I32)[0])
            }
            Rep::I64 => {
                let (value, over) = self.checked_64(name, kind, a[0], b[0], carry);
                (vec![value], over)
            }
            _ if name == "mul" => self.checked_product(kind, &a, &b),
            _ => self.checked_128(name == "add", kind, &a, &b, carry),
        };
        self.get_all(&value);
        self.store(ty, first);
        self.code.get(over);
        self.store(Ty::Bool, second)
    }

    /// The high half of two numbers next to each other shifted left, or the low half of them shifted right.
    pub fn funnel(&mut self, left: bool, ty: Ty, sources: &[Operand]) {
        let kind = Kind::of(ty);
        self.push(sources[0]);
        if kind.rep == Rep::I32 {
            self.as_unsigned(kind)
        }
        let high = self.save(kind.rep);
        self.push(sources[1]);
        if kind.rep == Rep::I32 {
            self.as_unsigned(kind)
        }
        let low = self.save(kind.rep);
        self.push(sources[2]);
        let other = self.scalar_of(sources[2]);
        self.shift_amount(kind, other);
        match kind.rep {
            Rep::I32 => {
                let n = self.save(Rep::I32)[0];
                self.code.get(high[0]);
                self.code.op("i64.extend_i32_u");
                self.code.i64(kind.bits as i64);
                self.code.op("i64.shl");
                self.code.get(low[0]);
                self.code.ops("i64.extend_i32_u i64.or");
                self.code.get(n);
                self.code.i32(kind.bits as i32 - 1);
                self.code.ops("i32.and i64.extend_i32_u");
                if left {
                    self.code.op("i64.shl");
                    self.code.i64(kind.bits as i64);
                }
                self.code.ops("i64.shr_u i32.wrap_i64");
                self.normalize(kind)
            }
            Rep::I64 => {
                self.code.i64(63);
                self.code.op("i64.and");
                let n = self.save(Rep::I64)[0];
                let (main, rest) = if left { (high[0], low[0]) } else { (low[0], high[0]) };
                self.code.get(main);
                self.get_all(&[main, n]);
                self.code.op(if left { "i64.shl" } else { "i64.shr_u" });
                self.code.get(rest);
                self.code.i64(64);
                self.code.get(n);
                self.code.op("i64.sub");
                self.code.op(if left { "i64.shr_u" } else { "i64.shl" });
                self.code.op("i64.or");
                self.code.get(n);
                self.code.ops("i64.eqz select")
            }
            _ => self.missing("a funnel shift of 256 bits"),
        }
    }

    // ---- Unary operations

    pub fn unary(&mut self, op: UnaryOp, ty: Ty) {
        let kind = Kind::of(ty);
        if kind.is_float() {
            return match op {
                UnaryOp::Neg => self.op(kind, "neg"),
                UnaryOp::Abs(_) => self.op(kind, "abs"),
                UnaryOp::Sqrt(_) => self.op(kind, "sqrt"),
                UnaryOp::IsNan => {
                    let a = self.save(kind.rep)[0];
                    self.get_all(&[a, a]);
                    self.op(kind, "ne")
                }
                UnaryOp::Canonical => {
                    let a = self.save(kind.rep)[0];
                    self.code.get(a);
                    match kind.rep {
                        Rep::F32 => self.code.f32(f32::NAN.to_bits()),
                        _ => self.code.f64(f64::NAN.to_bits()),
                    }
                    self.get_all(&[a, a]);
                    self.op(kind, "eq");
                    self.code.op("select")
                }
                UnaryOp::ToWhole(_, Rounding::TowardZero) => self.op(kind, "trunc"),
                UnaryOp::ToWhole(_, Rounding::TowardNegative) => self.op(kind, "floor"),
                UnaryOp::ToWhole(_, Rounding::TowardPositive) => self.op(kind, "ceil"),
                UnaryOp::ToWhole(_, Rounding::TiesEven) => self.op(kind, "nearest"),
                UnaryOp::ToWhole(_, Rounding::TiesAway) => {
                    // Adding the number below a half moves no other number past the next whole one.
                    let a = self.save(kind.rep)[0];
                    self.code.get(a);
                    match kind.rep {
                        Rep::F32 => self.code.f32(0.5f32.to_bits() - 1),
                        _ => self.code.f64(0.5f64.to_bits() - 1),
                    }
                    self.code.get(a);
                    self.op(kind, "copysign");
                    self.op(kind, "add");
                    self.op(kind, "trunc")
                }
                _ => self.missing(&format!("{op:?} of a float")),
            };
        }
        if kind.bits == 1 {
            return self.code.op("i32.eqz");
        }
        if kind.rep == Rep::I128 {
            return self.wide_unary(op, kind);
        }
        let small = kind.rep == Rep::I32 && kind.bits < 32;
        match op {
            UnaryOp::Neg => {
                let a = self.save(kind.rep)[0];
                self.literal(kind, 0);
                self.code.get(a);
                self.op(kind, "sub");
                self.normalize(kind)
            }
            UnaryOp::Not => {
                self.literal(kind, u128::MAX);
                self.op(kind, "xor");
                self.normalize(kind)
            }
            UnaryOp::Abs(mode) => {
                let a = self.save(kind.rep)[0];
                self.literal(kind, 0);
                self.code.get(a);
                self.op(kind, "sub");
                self.normalize(kind);
                self.code.get(a);
                self.code.get(a);
                self.literal(kind, 0);
                self.op(kind, "lt_s");
                self.code.op("select");
                if mode == Mode::Saturating {
                    let r = self.save(kind.rep)[0];
                    self.literal(kind, kind.greatest());
                    self.code.get(r);
                    self.code.get(r);
                    self.literal(kind, 0);
                    self.op(kind, "lt_s");
                    self.code.op("select")
                }
            }
            UnaryOp::LeadingZeros => {
                self.as_unsigned(kind);
                self.op(kind, "clz");
                if small {
                    self.code.i32(32 - kind.bits as i32);
                    self.code.op("i32.sub")
                }
            }
            UnaryOp::TrailingZeros => {
                if small {
                    self.code.i32(1 << kind.bits);
                    self.code.op("i32.or")
                }
                self.op(kind, "ctz")
            }
            UnaryOp::CountOnes => {
                self.as_unsigned(kind);
                self.op(kind, "popcnt")
            }
            UnaryOp::SwapBytes | UnaryOp::ReverseBits => {
                if op == UnaryOp::SwapBytes && kind.bits == 8 {
                    return;
                }
                if kind.rep == Rep::I32 {
                    self.code.op("i64.extend_i32_u")
                }
                self.call(if op == UnaryOp::SwapBytes { "swap_bytes" } else { "reverse_bits" });
                if kind.rep == Rep::I32 {
                    self.code.i64(64 - kind.bits as i64);
                    self.code.ops("i64.shr_u i32.wrap_i64");
                    self.normalize(kind)
                }
            }
            _ => self.missing(&format!("{op:?} of an integer")),
        }
    }

    fn wide_unary(&mut self, op: UnaryOp, kind: Kind) {
        let a = self.save(Rep::I128);
        let (low, high) = (a[0], a[1]);
        match op {
            UnaryOp::Not => {
                self.get_all(&a);
                self.complement()
            }
            UnaryOp::Neg => {
                self.get_all(&a);
                self.code.i64(-1);
                self.call("negate_if")
            }
            UnaryOp::Abs(mode) => {
                self.get_all(&[low, high, high]);
                self.code.i64(63);
                self.code.op("i64.shr_s");
                self.call("negate_if");
                if mode == Mode::Saturating {
                    // Only the least is still negative, and the greatest is one less than it.
                    let r = self.save(Rep::I128);
                    self.code.get(r[1]);
                    self.code.i64(63);
                    self.code.op("i64.shr_s");
                    let mask = self.save(Rep::I64)[0];
                    for it in r {
                        self.get_all(&[it, mask]);
                        self.code.op("i64.xor")
                    }
                }
            }
            UnaryOp::CountOnes => {
                self.code.get(low);
                self.code.op("i64.popcnt");
                self.code.get(high);
                self.code.ops("i64.popcnt i64.add");
                self.code.i64(0)
            }
            UnaryOp::LeadingZeros | UnaryOp::TrailingZeros => {
                let (first, then, op) =
                    if op == UnaryOp::LeadingZeros { (high, low, "i64.clz") } else { (low, high, "i64.ctz") };
                self.code.get(then);
                self.code.op(op);
                self.code.i64(64);
                self.code.op("i64.add");
                self.code.get(first);
                self.code.op(op);
                self.code.get(first);
                self.code.ops("i64.eqz select");
                self.code.i64(0)
            }
            UnaryOp::SwapBytes | UnaryOp::ReverseBits => {
                let routine = if op == UnaryOp::SwapBytes { "swap_bytes" } else { "reverse_bits" };
                self.code.get(high);
                self.call(routine);
                self.code.get(low);
                self.call(routine)
            }
            _ => self.missing(&format!("{op:?} of {} bits", kind.bits)),
        }
    }

    // ---- Casts

    /// An exact cast, or one that cuts an integer or rounds a float.
    pub fn cast(&mut self, from: Ty, to: Ty) {
        let (old, new) = (Kind::of(from), Kind::of(to));
        match (old.is_float(), new.is_float()) {
            (false, false) => match (old.rep, new.rep) {
                (Rep::I32, Rep::I32) => {
                    if new.bits < old.bits || new.signed != old.signed {
                        self.normalize(new)
                    }
                }
                (Rep::I32, Rep::I64) => self.widen(old),
                (Rep::I64, Rep::I32) => {
                    self.code.op("i32.wrap_i64");
                    self.normalize(new)
                }
                (Rep::I32 | Rep::I64, Rep::I128) => {
                    self.widen(old);
                    if old.signed {
                        let a = self.save(Rep::I64)[0];
                        self.get_all(&[a, a]);
                        self.code.i64(63);
                        self.code.op("i64.shr_s")
                    } else {
                        self.code.i64(0)
                    }
                }
                (Rep::I128, Rep::I64) => self.code.op("drop"),
                (Rep::I128, Rep::I32) => {
                    self.code.ops("drop i32.wrap_i64");
                    self.normalize(new)
                }
                _ => {}
            },
            (false, true) => {
                if old.rep == Rep::I128 {
                    return self.missing("a cast of 128 bits to a float");
                }
                self.code.op(&format!(
                    "{}.convert_{}_{}",
                    new.prefix(),
                    old.prefix(),
                    if old.signed { "s" } else { "u" }
                ))
            }
            (true, false) => self.float_to_int(old, new),
            (true, true) => match (old.rep, new.rep) {
                (Rep::F32, Rep::F64) => self.code.op("f64.promote_f32"),
                (Rep::F64, Rep::F32) => self.code.op("f32.demote_f64"),
                _ => {}
            },
        }
    }

    /// Cuts the fraction off, and gives the nearest integer that there is. NaN gives 0.
    fn float_to_int(&mut self, old: Kind, new: Kind) {
        if new.rep == Rep::I128 {
            return self.missing("a cast of a float to 128 bits");
        }
        let sign = if new.signed { "s" } else { "u" };
        self.code.op(&format!("{}.trunc_sat_{}_{sign}", new.prefix(), old.prefix()));
        if new.bits < 32 {
            let a = self.save(Rep::I32)[0];
            for (limit, op) in [(new.greatest(), "lt"), (new.least(), "gt")] {
                self.code.i32(limit as i32);
                let limit = self.save(Rep::I32)[0];
                self.get_all(&[a, limit, a, limit]);
                self.code.op(&format!("i32.{op}_{sign}"));
                self.code.op("select");
                self.code.set(a)
            }
            self.code.get(a)
        }
    }

    pub fn saturating_cast(&mut self, from: Ty, to: Ty) {
        let (old, new) = (Kind::of(from), Kind::of(to));
        if old.is_float() || new.is_float() {
            return self.cast(from, to);
        }
        // In 128 bits, where only u128 and i128 don't fit each other.
        let middle = Ty::Int(if old.signed { IntTy::I128 } else { IntTy::U128 });
        let wide = Kind::of(middle);
        self.cast(from, middle);
        let a = self.save(Rep::I128);
        // The limits as numbers of the middle type. What it can't hold needs no check.
        let greatest = if new.bits == 128 && !new.signed && old.signed { None } else { Some(new.greatest()) };
        let least = match (old.signed, new.signed) {
            (false, _) => None,
            (true, false) => Some(0),
            (true, true) => Some(new.least()),
        };
        for (limit, op) in [(greatest, "lt"), (least, "gt")] {
            let Some(limit) = limit else { continue };
            self.get_all(&a);
            self.literal(wide, limit);
            self.compare(wide, op);
            let holds = self.save(Rep::I32)[0];
            for (i, it) in a.iter().enumerate() {
                self.code.get(*it);
                self.code.i64((limit >> (64 * i)) as i64);
                self.code.get(holds);
                self.code.op("select");
                self.code.set(*it)
            }
        }
        self.get_all(&a);
        self.cast(middle, to)
    }

    pub fn bit_cast(&mut self, from: Ty, to: Ty) {
        match (rep_of(from), rep_of(to)) {
            (Rep::F32, Rep::I32) => self.code.op("i32.reinterpret_f32"),
            (Rep::I32, Rep::F32) => self.code.op("f32.reinterpret_i32"),
            (Rep::F64, Rep::I64) => self.code.op("i64.reinterpret_f64"),
            (Rep::I64, Rep::F64) => self.code.op("f64.reinterpret_i64"),
            _ => self.cast(from, to),
        }
    }
}

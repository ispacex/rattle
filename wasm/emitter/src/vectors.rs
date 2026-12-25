// SPDX-License-Identifier: Apache-2.0
// Added in the ispacex/rattle fork; not part of the upstream release.

//! Vectors, which lie in memory and are worked on lane by lane, without WebAssembly's own vectors.

use crate::arith::Kind;
use crate::emit::{At, Emitter};
use crate::mir::*;
use crate::program::Rep;
use crate::types::*;

impl Emitter<'_> {
    /// A vector's lanes: their type, its size and how many there are.
    fn lanes(&mut self, ct: Ct) -> (Ct, Ty, u64, u64) {
        let Con::Simd(lane, count) = *self.program.types.con(ct) else {
            panic!("not a vector: {}", self.program.show(ct))
        };
        let size = self.program.types.size(lane);
        (lane, self.program.types.as_scalar(lane).unwrap(), size, count)
    }

    fn vector_type(&mut self, source: Operand) -> Ct {
        self.without_lanes(|it| it.type_of(source))
    }

    fn lane_at(&mut self, at: At, index: u32, size: u64) -> At {
        self.code.get(index);
        self.indexed(at, size)
    }

    /// Pushes whether the current lane of a mask is on.
    fn is_active(&mut self, mask: Mask, index: u32) {
        match mask {
            Mask::TrueLanes(source) => self.push(source),
            Mask::TopBits(source) => {
                self.push(source);
                let ty = self.scalar_of(source);
                self.top_bit(ty)
            }
            Mask::SetBits(source) => {
                self.push(source);
                let ty = self.scalar_of(source);
                self.cast(ty, Ty::Int(IntTy::U64));
                self.code.get(index);
                self.code.ops("i64.extend_i32_u i64.shr_u i32.wrap_i64");
                self.code.i32(1);
                self.code.op("i32.and")
            }
            Mask::FirstLanes(source) => {
                self.code.get(index);
                self.code.op("i64.extend_i32_u");
                self.push(source);
                let ty = self.scalar_of(source);
                self.cast(ty, Ty::Int(IntTy::U64));
                self.code.op("i64.lt_u")
            }
        }
    }

    fn top_bit(&mut self, ty: Ty) {
        let kind = Kind::of(ty);
        if kind.bits == 1 {
            return;
        }
        if kind.rep == Rep::I64 {
            self.code.i64(63);
            return self.code.ops("i64.shr_u i32.wrap_i64");
        }
        self.code.i32(kind.bits as i32 - 1);
        self.code.op("i32.shr_u");
        self.code.i32(1);
        self.code.op("i32.and")
    }

    /// Pushes a scalar, or writes a vector to `to`.
    pub fn vector(&mut self, op: &VectorOp, ct: Ct, to: Option<At>) {
        if self.program.counts.is_some() {
            let text = format!("{op:?}");
            let own = self.program.show(ct);
            let mut name = text.split('(').next().unwrap().to_string();
            if let VectorOp::EachLane(inner) | VectorOp::AllOnesIf(inner) = op {
                name += &format!(" {}", format!("{inner:?}").split(',').next().unwrap());
            }
            self.program.count(&format!("Vector {name} to {own}"));
        }
        match op {
            VectorOp::Fold(op, start, source) => {
                let own = self.vector_type(*source);
                let (_, ty, _, count) = self.lanes(own);
                let kind = Kind::of(ty);
                self.push(*start);
                let total = self.save(kind.rep);
                self.each_lane(count, |it, _| {
                    it.get_all(&total);
                    it.push(*source);
                    it.binary(*op, ty, ty);
                    total.iter().rev().for_each(|local| it.code.set(*local));
                });
                return self.get_all(&total);
            }
            VectorOp::GetLane(source, position) => {
                let own = self.vector_type(*source);
                let (_, ty, size, _) = self.lanes(own);
                let at = self.at(*source);
                self.push_index(*position);
                let at = self.indexed(at, size);
                return self.load(ty, at);
            }
            VectorOp::ToBitmask(source) => {
                let own = self.vector_type(*source);
                let (_, ty, _, count) = self.lanes(own);
                self.code.i64(0);
                let bits = self.save(Rep::I64)[0];
                self.each_lane(count, |it, index| {
                    it.push(*source);
                    it.top_bit(ty);
                    it.code.op("i64.extend_i32_u");
                    it.code.get(index);
                    it.code.ops("i64.extend_i32_u i64.shl");
                    it.code.get(bits);
                    it.code.op("i64.or");
                    it.code.set(bits)
                });
                return self.code.get(bits);
            }
            VectorOp::MaskedStore(mask, pointer, source) | VectorOp::Scatter(mask, pointer, source) => {
                let own = self.vector_type(*source);
                let (_, ty, size, count) = self.lanes(own);
                return self.each_lane(count, |it, index| {
                    it.is_active(*mask, index);
                    it.code.if_();
                    let at = it.lane_pointer(op, *pointer, index, size);
                    it.push(*source);
                    it.store(ty, at);
                    it.code.op("end")
                });
            }
            VectorOp::Sha256Rounds(..) | VectorOp::Sha256Schedule(..) => {
                return self.missing("SHA-256's own instructions");
            }
            _ => {}
        }
        let Some(to) = to else { panic!("a vector without a place") };
        let whole = self.program.types.size(ct);
        match op {
            VectorOp::FromArray(source) | VectorOp::ToArray(source) | VectorOp::Reinterpret(source) => {
                let from = self.at(*source);
                return self.copy(to, from, whole);
            }
            _ => {}
        }
        let (lane, ty, size, count) = self.lanes(ct);
        match op {
            VectorOp::EachLane(rvalue) => self.each_lane(count, |it, index| {
                let at = it.lane_at(to, index, size);
                it.evaluate(rvalue, lane, None);
                it.store(ty, at)
            }),
            VectorOp::AllOnesIf(rvalue) => {
                let bool_type = self.program.types.scalar(Ty::Bool);
                self.each_lane(count, |it, index| {
                    let at = it.lane_at(to, index, size);
                    it.evaluate(rvalue, bool_type, None);
                    // As a signed number it is 0 or -1.
                    let on = it.save(Rep::I32)[0];
                    it.code.i32(0);
                    it.code.get(on);
                    it.code.op("i32.sub");
                    it.cast(Ty::Int(IntTy::I32), ty);
                    it.store(ty, at)
                })
            }
            VectorOp::LaneIndices => self.each_lane(count, |it, index| {
                let at = it.lane_at(to, index, size);
                it.code.get(index);
                it.cast(Ty::Int(IntTy::U32), ty);
                it.store(ty, at)
            }),
            VectorOp::Select(mask, on_true, on_false) => self.each_lane(count, |it, index| {
                let at = it.lane_at(to, index, size);
                let rep = Kind::of(ty).rep;
                it.is_active(*mask, index);
                let on = it.save(Rep::I32)[0];
                it.push(*on_true);
                let a = it.save(rep);
                it.push(*on_false);
                let b = it.save(rep);
                it.get_all(&[a[0], b[0], on]);
                it.code.op("select");
                it.store(ty, at)
            }),
            VectorOp::SetLane(source, position, new) => {
                let from = self.at(*source);
                self.push(*new);
                let new = self.save(Kind::of(ty).rep);
                self.copy(to, from, whole);
                self.push_index(*position);
                let at = self.indexed(to, size);
                self.get_all(&new);
                self.store(ty, at)
            }
            VectorOp::Shuffle(first, second, indices) => {
                let half = self.both(*first, *second);
                let own = self.room(whole, 16);
                for (i, index) in indices.iter().enumerate() {
                    self.load(ty, half.plus(*index as u64 * size));
                    self.store(ty, own.plus(i as u64 * size))
                }
                self.copy(to, own, whole)
            }
            VectorOp::ShuffleBy(first, second, indices) => {
                let half = self.both(*first, *second);
                let own = self.room(whole, 16);
                self.each_lane(count, |it, index| {
                    let at = it.lane_at(own, index, size);
                    it.push_index(*indices);
                    let from = it.indexed(half, size);
                    it.load(ty, from);
                    it.store(ty, at)
                });
                self.copy(to, own, whole)
            }
            VectorOp::Swizzle(block, table, indices) => {
                let table_type = self.vector_type(*table);
                let (_, _, _, table_count) = self.lanes(table_type);
                let from = self.at(*table);
                let own = self.room(whole, 16);
                let within = block.map_or(table_count, |it| it as u64);
                self.each_lane(count, |it, index| {
                    let at = it.lane_at(own, index, size);
                    it.push(*indices);
                    let index_type = it.scalar_of(*indices);
                    it.cast(index_type, Ty::Int(IntTy::U64));
                    let wanted = it.save(Rep::I64)[0];
                    it.code.get(wanted);
                    it.code.i64(within as i64);
                    it.code.op("i64.lt_u");
                    it.code.if_();
                    it.code.get(wanted);
                    it.code.op("i32.wrap_i64");
                    if block.is_some() {
                        it.code.get(index);
                        it.code.get(index);
                        it.code.i32(within as i32);
                        it.code.ops("i32.rem_u i32.sub i32.add")
                    }
                    let found = it.indexed(from, size);
                    it.load(ty, found);
                    it.store(ty, at);
                    it.code.op("else");
                    it.number(ty, 0);
                    it.store(ty, at);
                    it.code.op("end")
                });
                self.copy(to, own, whole)
            }
            VectorOp::ToBools(mask) => self.each_lane(count, |it, index| {
                let at = it.lane_at(to, index, size);
                it.is_active(*mask, index);
                it.store(ty, at)
            }),
            VectorOp::MaskedLoad(mask, pointer, otherwise) | VectorOp::Gather(mask, pointer, otherwise) => {
                self.each_lane(count, |it, index| {
                    let at = it.lane_at(to, index, size);
                    it.is_active(*mask, index);
                    it.code.if_();
                    let from = it.lane_pointer(op, *pointer, index, size);
                    it.load(ty, from);
                    it.store(ty, at);
                    it.code.op("else");
                    it.push(*otherwise);
                    it.store(ty, at);
                    it.code.op("end")
                })
            }
            _ => unreachable!(),
        }
    }

    /// Two vectors next to each other.
    fn both(&mut self, first: Operand, second: Operand) -> At {
        let ct = self.vector_type(first);
        let size = self.program.types.size(ct);
        let at = self.room(2 * size, 16);
        for (i, it) in [first, second].into_iter().enumerate() {
            let from = self.at(it);
            self.copy(at.plus(i as u64 * size), from, size)
        }
        at
    }

    fn lane_pointer(&mut self, op: &VectorOp, pointer: Operand, index: u32, size: u64) -> At {
        self.push(pointer);
        let at = self.base();
        if let VectorOp::Gather(..) | VectorOp::Scatter(..) = op {
            return at;
        }
        self.lane_at(at, index, size)
    }
}


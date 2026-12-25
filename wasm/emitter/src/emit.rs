// SPDX-License-Identifier: Apache-2.0
// Added in the ispacex/rattle fork; not part of the upstream release.

//! Writes one instance of a function. rattle/compiler/interpreter says what each statement means.
//!
//! Pointers have 64 bits, as in MIR, and are cut to 32 where memory is used. Scalars are WebAssembly's
//! locals, small integers extended by their sign to 32 bits. Other values lie in the function's frame on a
//! stack in memory. Such an argument is passed by address, and such a result is written to an address that
//! the caller gives last.

use crate::arith::Kind;
use crate::mir::*;
use crate::program::{Program, Rep, rep_of};
use crate::runtime::{ABORT, SP, STACK_LIMIT, SYSTEM_CALL};
use crate::types::*;
use crate::wasm::{Code, Func, V};

/// An address: that in an `i32` local, and some bytes further.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct At {
    pub base: u32,
    pub offset: u32,
}

impl At {
    pub fn plus(self, more: u64) -> At {
        At { base: self.base, offset: self.offset + more as u32 }
    }
}

#[derive(Clone, Copy, Debug)]
enum Home {
    /// The first of its locals.
    Locals(u32),
    Memory(At),
}

struct Var {
    ct: Ct,
    rep: Rep,
    home: Home,
}

pub struct Emitter<'p> {
    pub program: &'p mut Program,
    env: Env,
    pub code: Code,
    locals: Vec<V>,
    param_count: u32,
    free: [Vec<u32>; 4],
    in_use: Vec<(V, u32)>,
    vars: Vec<Var>,
    frame: u32,
    /// The stack's top when the function began.
    saved: u32,
    frame_at: u64,
    frame_size: u64,
    frame_align: u64,
    /// Of `Block` and `Loop`: how deep the label is.
    scopes: Vec<u32>,
    depth: u32,
    out: u32,
    result: Rep,
    result_size: u64,
    /// The local that counts lanes, while an operation is done for each lane.
    lane: Option<u32>,
    dead: bool,
}

fn assigned(body: &Body, out: &mut Vec<Local>) {
    for statement in body {
        match statement {
            Statement::Assign(it, _)
            | Statement::Vector(it, _)
            | Statement::Bulk(it, ..)
            | Statement::Call(it, ..)
            | Statement::ReadConstant(it, ..) => out.push(*it),
            Statement::WithStorage(it, _, body) => {
                out.push(*it);
                assigned(body, out)
            }
            Statement::WithWitness(.., body) | Statement::Block(body) | Statement::Loop(body) => {
                assigned(body, out)
            }
            Statement::Cond(_, a, b) => {
                assigned(a, out);
                assigned(b, out)
            }
            Statement::Switch(_, arms, body) => {
                arms.iter().for_each(|it| assigned(&it.body, out));
                assigned(body, out)
            }
            _ => {}
        }
    }
}

fn abort_only(name: String, kind: AbortKind, ty: u32) -> Func {
    let mut code = Code::default();
    code.i32(kind as i32);
    code.call(ABORT);
    code.ops("unreachable end");
    Func { ty, locals: Vec::new(), code: code.bytes, name }
}

pub fn function(program: &mut Program, id: Id, arguments: &[Ct]) -> Func {
    let mut name = program.names.get(&id).cloned().unwrap_or_else(|| format!("{id:x}"));
    let Some(function) = program.function(id) else { panic!("no function {name}") };
    if !arguments.is_empty() {
        let all: Vec<String> = arguments.iter().map(|it| program.show(*it)).collect();
        name = format!("{name}<{}>", all.join(", "));
        if name.len() > 300 {
            let cut = (0..=300).rev().find(|i| name.is_char_boundary(*i)).unwrap();
            name.truncate(cut);
        }
    }
    assert_eq!(function.generics.parameter_count as usize, arguments.len(), "arguments of {name}");
    let env = program.types.environment(&function.generics.terms, arguments);

    let mut values = Vec::new();
    let mut parameters = Vec::new();
    for ty in &function.parameters {
        let ct = program.types.resolve(&env, *ty).unwrap_or_else(|| panic!("a parameter of {name}"));
        let rep = program.rep(ct);
        parameters.push((ct, rep, values.len() as u32));
        values.extend(rep.values());
    }
    let result = program.types.resolve(&env, function.result).unwrap();
    let rep = program.rep(result);
    let out = values.len() as u32;
    let results = match rep {
        Rep::Mem => {
            values.push(V::I32);
            Vec::new()
        }
        _ => rep.values().to_vec(),
    };
    let param_count = values.len() as u32;
    let ty = program.module.ty((values, results));

    // As in the interpreter, a function whose types nest too deeply ends the program when it is called.
    if env.iter().any(Option::is_none) {
        return abort_only(name, AbortKind::TypeOverflow, ty);
    }

    let result_size = program.types.size(result);
    let mut it = Emitter {
        program,
        env,
        code: Code::default(),
        locals: Vec::new(),
        param_count,
        free: Default::default(),
        in_use: Vec::new(),
        vars: Vec::new(),
        frame: 0,
        saved: 0,
        frame_at: 0,
        frame_size: 0,
        frame_align: 16,
        scopes: Vec::new(),
        depth: 0,
        out,
        result: rep,
        result_size,
        lane: None,
        dead: false,
    };
    it.frame = it.new_local(V::I32);
    it.saved = it.new_local(V::I32);
    let mut written = Vec::new();
    assigned(&function.body, &mut written);
    let mut copied = Vec::new();
    for (i, (ct, rep, first)) in parameters.into_iter().enumerate() {
        let home = match rep {
            Rep::Mem => {
                let given = At { base: first, offset: 0 };
                if written.contains(&(i as u32)) {
                    let own = it.reserve(ct);
                    copied.push((own, given, it.program.types.size(ct)));
                    Home::Memory(own)
                } else {
                    Home::Memory(given)
                }
            }
            _ => Home::Locals(first),
        };
        it.vars.push(Var { ct, rep, home });
    }
    for ty in &function.variables {
        it.declare(*ty);
    }
    if let Entry::Resume(..) = function.entry {
        it.missing("a coroutine that resumes");
    }
    for (to, from, size) in copied {
        it.copy(to, from, size);
    }
    it.body(&function.body);
    // Falling off the end is as undefined as `Unreachable`.
    it.code.ops("unreachable end");
    let body = std::mem::take(&mut it.code);
    it.code.global_get(SP);
    it.code.set(it.saved);
    if it.frame_size > 0 {
        let size = it.frame_size.next_multiple_of(16) as u32;
        let align = it.frame_align as i32;
        let code = &mut it.code;
        code.global_get(SP);
        code.global_get(STACK_LIMIT);
        code.op("i32.sub");
        code.i32((size + align as u32) as i32);
        code.op("i32.lt_u");
        code.if_();
        code.i32(AbortKind::StackOverflow as i32);
        code.call(ABORT);
        code.ops("unreachable end");
        code.global_get(SP);
        code.i32(size as i32);
        code.op("i32.sub");
        if align > 16 {
            code.i32(-align);
            code.op("i32.and");
        }
        code.tee(it.frame);
        code.global_set(SP);
    }
    it.code.bytes.extend(body.bytes);
    Func { ty, locals: it.locals, code: it.code.bytes, name }
}

impl Emitter<'_> {
    // ---- Locals and the frame

    fn new_local(&mut self, ty: V) -> u32 {
        self.locals.push(ty);
        self.param_count + self.locals.len() as u32 - 1
    }

    /// A local that is this statement's until its end.
    pub fn temp(&mut self, ty: V) -> u32 {
        let new = match self.free[ty as usize].pop() {
            Some(found) => found,
            None => self.new_local(ty),
        };
        self.in_use.push((ty, new));
        new
    }

    fn end_statement(&mut self, frame_at: u64) {
        while let Some((ty, it)) = self.in_use.pop() {
            self.free[ty as usize].push(it);
        }
        self.frame_at = frame_at;
    }

    /// Room in the frame, until `frame_at` is set back.
    pub fn room(&mut self, size: u64, align: u64) -> At {
        let offset = self.frame_at.next_multiple_of(align.max(1));
        self.frame_at = offset + size;
        self.frame_size = self.frame_size.max(self.frame_at);
        self.frame_align = self.frame_align.max(align);
        At { base: self.frame, offset: offset as u32 }
    }

    fn reserve(&mut self, ct: Ct) -> At {
        let layout = self.program.types.layout(ct);
        layout.map_or(At { base: self.frame, offset: 0 }, |it| self.room(it.size, it.align))
    }

    fn declare(&mut self, ty: Ty) {
        let ct = self.concrete(ty);
        let rep = self.program.rep(ct);
        let home = if rep == Rep::Mem {
            Home::Memory(self.reserve(ct))
        } else {
            let mut first = self.param_count + self.locals.len() as u32;
            if rep.values().is_empty() {
                first = 0;
            }
            for ty in rep.values() {
                self.new_local(*ty);
            }
            Home::Locals(first)
        };
        self.vars.push(Var { ct, rep, home });
    }

    pub fn concrete(&mut self, ty: Ty) -> Ct {
        self.program.types.resolve(&self.env, ty).unwrap()
    }

    pub fn scalar(&mut self, ty: Ty) -> Ty {
        let ct = self.concrete(ty);
        self.program.types.as_scalar(ct).unwrap_or_else(|| panic!("not a scalar: {}", self.program.show(ct)))
    }

    /// Code that can't be written yet. It ends the program if it is reached.
    pub fn missing(&mut self, what: &str) {
        self.program.miss(what);
        self.code.i32(99);
        self.code.call(ABORT);
        self.code.op("unreachable");
    }

    pub fn call(&mut self, routine: &str) {
        let f = self.program.routines[routine];
        self.code.call(f);
    }

    /// Takes the value on the stack.
    pub fn save(&mut self, rep: Rep) -> Vec<u32> {
        let all: Vec<u32> = rep.values().iter().map(|ty| self.temp(*ty)).collect();
        all.iter().rev().for_each(|it| self.code.set(*it));
        all
    }

    pub fn get_all(&mut self, all: &[u32]) {
        all.iter().for_each(|it| self.code.get(*it));
    }

    // ---- Memory

    pub fn push_at(&mut self, at: At) {
        self.code.get(at.base);
        if at.offset != 0 {
            self.code.i32(at.offset as i32);
            self.code.op("i32.add");
        }
    }

    pub fn copy(&mut self, to: At, from: At, size: u64) {
        if size == 0 || to == from {
            return;
        }
        if size > 64 {
            self.push_at(to);
            self.push_at(from);
            self.code.i32(size as i32);
            self.code.op("memory.copy");
            return;
        }
        let mut done = 0;
        for (step, load, store) in [
            (8, "i64.load", "i64.store"),
            (4, "i32.load", "i32.store"),
            (2, "i32.load16_u", "i32.store16"),
            (1, "i32.load8_u", "i32.store8"),
        ] {
            while size - done >= step {
                self.code.get(to.base);
                self.code.get(from.base);
                self.code.mem(load, from.offset + done as u32);
                self.code.mem(store, to.offset + done as u32);
                done += step;
            }
        }
    }

    /// Pushes a scalar from memory.
    pub fn load(&mut self, ty: Ty, at: At) {
        let one = match ty {
            Ty::Unit => return,
            Ty::Bool => "i32.load8_u",
            Ty::Int(it) => match it {
                IntTy::U8 => "i32.load8_u",
                IntTy::I8 => "i32.load8_s",
                IntTy::U16 => "i32.load16_u",
                IntTy::I16 => "i32.load16_s",
                IntTy::U32 | IntTy::I32 => "i32.load",
                _ => "i64.load",
            },
            _ => match rep_of(ty) {
                Rep::F32 => "f32.load",
                Rep::F64 => "f64.load",
                _ => "i64.load",
            },
        };
        self.code.get(at.base);
        self.code.mem(one, at.offset);
        if rep_of(ty) == Rep::I128 {
            self.code.get(at.base);
            self.code.mem(one, at.offset + 8);
        }
    }

    /// Stores the scalar on the stack.
    pub fn store(&mut self, ty: Ty, at: At) {
        let one = match rep_of(ty) {
            Rep::None => return,
            Rep::I32 => match ty {
                Ty::Int(IntTy::U32 | IntTy::I32) => "i32.store",
                Ty::Int(IntTy::U16 | IntTy::I16) => "i32.store16",
                _ => "i32.store8",
            },
            Rep::F32 => "f32.store",
            Rep::F64 => "f64.store",
            _ => "i64.store",
        };
        let all = self.save(rep_of(ty));
        for (i, it) in all.iter().enumerate() {
            self.code.get(at.base);
            self.code.get(*it);
            self.code.mem(one, at.offset + 8 * i as u32);
        }
    }

    /// Takes a 64-bit address from the stack.
    pub fn base(&mut self) -> At {
        self.code.op("i32.wrap_i64");
        let base = self.temp(V::I32);
        self.code.set(base);
        At { base, offset: 0 }
    }

    /// Takes an index as an `i32` from the stack.
    pub fn indexed(&mut self, at: At, size: u64) -> At {
        self.code.i32(size as i32);
        self.code.op("i32.mul");
        self.code.get(at.base);
        self.code.op("i32.add");
        let base = self.temp(V::I32);
        self.code.set(base);
        At { base, offset: at.offset }
    }

    // ---- Operands

    fn var(&self, local: Local) -> (Ct, Rep, Home) {
        let it = &self.vars[local as usize];
        (it.ct, it.rep, it.home)
    }

    /// An operand's type, or its lanes' type while an operation is done for each lane.
    pub fn type_of(&mut self, source: Operand) -> Ct {
        match source {
            Operand::Copy(local) => {
                let ct = self.vars[local as usize].ct;
                match self.program.types.con(ct) {
                    Con::Simd(lane, _) if self.lane.is_some() => *lane,
                    _ => ct,
                }
            }
            Operand::Constant(ty, _) | Operand::WideConstant(ty, _) => self.concrete(ty),
        }
    }

    pub fn rep(&mut self, source: Operand) -> Rep {
        let ct = self.type_of(source);
        self.program.rep(ct)
    }

    pub fn scalar_of(&mut self, source: Operand) -> Ty {
        let ct = self.type_of(source);
        self.program.types.as_scalar(ct).unwrap_or_else(|| panic!("not a scalar: {}", self.program.show(ct)))
    }

    /// Where a value in memory is.
    pub fn at(&mut self, source: Operand) -> At {
        match source {
            Operand::Copy(local) => match self.var(local).2 {
                Home::Memory(at) => at,
                Home::Locals(_) => panic!("a scalar has no address"),
            },
            // Only uninitialized bytes can be such a constant.
            _ => {
                let ct = self.type_of(source);
                self.reserve(ct)
            }
        }
    }

    /// Pushes a scalar, or the address of another value.
    pub fn push(&mut self, source: Operand) {
        match source {
            Operand::Copy(local) => {
                let (ct, rep, home) = self.var(local);
                match (home, rep) {
                    (Home::Locals(first), _) => {
                        (0..rep.values().len() as u32).for_each(|i| self.code.get(first + i))
                    }
                    (Home::Memory(at), _) => match (self.lane, self.program.types.con(ct).clone()) {
                        (Some(lane), Con::Simd(ty, _)) => {
                            let size = self.program.types.size(ty);
                            self.code.get(lane);
                            let at = self.indexed(at, size);
                            let ty = self.program.types.as_scalar(ty).unwrap();
                            self.load(ty, at)
                        }
                        _ => self.push_at(at),
                    },
                }
            }
            Operand::Constant(ty, bits) => self.constant(ty, bits as u128, source),
            Operand::WideConstant(ty, bits) => self.constant(ty, bits, source),
        }
    }

    fn constant(&mut self, ty: Ty, bits: u128, source: Operand) {
        let ct = self.concrete(ty);
        match self.program.types.as_scalar(ct) {
            Some(ty) => self.number(ty, bits),
            None if self.program.rep(ct) == Rep::Mem => {
                let at = self.at(source);
                self.push_at(at)
            }
            None => {}
        }
    }

    pub fn number(&mut self, ty: Ty, bits: u128) {
        match rep_of(ty) {
            Rep::None | Rep::Mem => {}
            Rep::I32 => {
                let bits = bits as u32;
                self.code.i32(match ty {
                    Ty::Int(IntTy::I8) => bits as i8 as i32,
                    Ty::Int(IntTy::I16) => bits as i16 as i32,
                    _ => bits as i32,
                })
            }
            Rep::I64 => self.code.i64(bits as i64),
            Rep::I128 => {
                self.code.i64(bits as i64);
                self.code.i64((bits >> 64) as i64)
            }
            Rep::F32 => self.code.f32(bits as u32),
            Rep::F64 => self.code.f64(bits as u64),
        }
    }

    /// Pushes an integer operand as an `i32`, for a length or index.
    pub fn push_index(&mut self, source: Operand) {
        self.push(source);
        match self.rep(source) {
            Rep::I64 => self.code.op("i32.wrap_i64"),
            Rep::I128 => self.code.ops("drop i32.wrap_i64"),
            _ => {}
        }
    }

    /// Writes an operand's value to memory.
    fn put(&mut self, source: Operand, to: At) {
        match self.rep(source) {
            Rep::None => {}
            Rep::Mem => {
                if let Operand::Copy(_) = source {
                    let ct = self.type_of(source);
                    let size = self.program.types.size(ct);
                    let from = self.at(source);
                    self.copy(to, from, size)
                }
            }
            _ => {
                let ty = self.scalar_of(source);
                self.push(source);
                self.store(ty, to)
            }
        }
    }

    /// Where a place is, and its type.
    fn place(&mut self, place: &Place) -> (At, Ct) {
        self.push(place.pointer);
        let mut at = self.base();
        let mut ct = self.concrete(place.ty);
        for projection in &place.projections {
            match projection {
                Projection::Field(variant, index) => {
                    let (offset, field) = self.program.field(ct, *variant, *index as u64);
                    at = at.plus(offset);
                    ct = field;
                }
                Projection::Element(index) => {
                    let (step, element) = self.program.field(ct, 0, 1);
                    self.push_index(*index);
                    at = self.indexed(at, step);
                    ct = element;
                }
                Projection::Further(count) => {
                    let size = self.program.types.size(ct);
                    self.push_index(*count);
                    at = self.indexed(at, size);
                }
                Projection::Unaligned => {}
            }
        }
        (at, ct)
    }

    /// Pushes a place's address, all 64 bits of it.
    fn address(&mut self, place: &Place) {
        self.push(place.pointer);
        let mut ct = self.concrete(place.ty);
        let mut offset = 0;
        for projection in &place.projections {
            let (index, step) = match projection {
                Projection::Field(variant, index) => {
                    let (more, field) = self.program.field(ct, *variant, *index as u64);
                    offset += more;
                    ct = field;
                    continue;
                }
                Projection::Element(index) => {
                    let (step, element) = self.program.field(ct, 0, 1);
                    ct = element;
                    (*index, step)
                }
                Projection::Further(count) => (*count, self.program.types.size(ct)),
                Projection::Unaligned => continue,
            };
            self.push(index);
            self.code.i64(step as i64);
            self.code.ops("i64.mul i64.add");
        }
        if offset != 0 {
            self.code.i64(offset as i64);
            self.code.op("i64.add");
        }
    }

    /// Pushes the number of the variant that is at an address.
    fn variant(&mut self, at: At, ct: Ct) {
        let layout = self.program.types.layout(ct).unwrap();
        let otherwise = layout.untagged.unwrap_or(0);
        if layout.tag_size == 0 {
            return self.code.i32(otherwise as i32);
        }
        let ty = match layout.tag_size {
            1 => IntTy::U8,
            2 => IntTy::U16,
            4 => IntTy::U32,
            _ => IntTy::U64,
        };
        let tagged: Vec<(u32, u64)> =
            layout.tags.iter().enumerate().filter_map(|(i, tag)| Some((i as u32, (*tag)?))).collect();
        self.load(Ty::Int(ty), at);
        // Most often the numbers differ from the variants by a fixed distance.
        let mask = if layout.tag_size == 8 { u64::MAX } else { (1 << (8 * layout.tag_size)) - 1 };
        let distance = tagged.first().map_or(0, |(i, tag)| tag.wrapping_sub(*i as u64) & mask);
        let is_even = tagged.iter().all(|(i, tag)| tag.wrapping_sub(*i as u64) & mask == distance);
        if !is_even {
            let wide = layout.tag_size == 8;
            let own = self.temp(if wide { V::I64 } else { V::I32 });
            self.code.set(own);
            self.code.i32(otherwise as i32);
            for (i, tag) in tagged {
                let so_far = self.temp(V::I32);
                self.code.set(so_far);
                self.code.i32(i as i32);
                self.code.get(so_far);
                self.code.get(own);
                if wide {
                    self.code.i64(tag as i64);
                    self.code.op("i64.eq");
                } else {
                    self.code.i32(tag as i32);
                    self.code.op("i32.eq");
                }
                self.code.op("select");
            }
            return;
        }
        if layout.tag_size == 8 {
            if distance != 0 {
                self.code.i64(distance as i64);
                self.code.op("i64.sub");
            }
        } else if distance != 0 {
            self.code.i32(distance as i32);
            self.code.op("i32.sub");
            self.code.i32(mask as i32);
            self.code.op("i32.and");
        }
        if layout.untagged.is_none() {
            if layout.tag_size == 8 {
                self.code.op("i32.wrap_i64");
            }
            return;
        }
        // The rest is the untagged one. Those between may be numbered so too, if they never occur.
        let count = layout.tags.len() as i32;
        if layout.tag_size == 8 {
            let own = self.temp(V::I64);
            self.code.tee(own);
            self.code.op("i32.wrap_i64");
            self.code.i32(otherwise as i32);
            self.code.get(own);
            self.code.i64(count as i64);
            self.code.op("i64.lt_u");
        } else {
            let own = self.temp(V::I32);
            self.code.tee(own);
            self.code.i32(otherwise as i32);
            self.code.get(own);
            self.code.i32(count);
            self.code.op("i32.lt_u");
        }
        self.code.op("select");
        // A number within the range that no variant has, such as an absent one's, is the untagged one's.
        let gaps: Vec<u32> = (0..count as u32)
            .filter(|i| layout.tags[*i as usize].is_none() && *i != otherwise)
            .collect();
        for gap in gaps {
            let own = self.temp(V::I32);
            self.code.set(own);
            self.code.i32(otherwise as i32);
            self.code.get(own);
            self.code.get(own);
            self.code.i32(gap as i32);
            self.code.ops("i32.eq select");
        }
    }

    // ---- Witnesses and functions

    fn known(&self, index: u32) -> Ct {
        self.env[index as usize].unwrap()
    }

    /// Pushes a table's address.
    fn table(&mut self, source: GenericArg) {
        match source {
            GenericArg::Known(index) => {
                let ct = self.known(index);
                let at = self.program.table(ct);
                self.code.i32(at as i32)
            }
            GenericArg::FromTable(table) => {
                self.push(table);
                self.code.op("i32.wrap_i64")
            }
            GenericArg::TablePart(table, index) => {
                self.push(table);
                self.code.op("i32.wrap_i64");
                self.code.mem("i32.load", 16 + 16 * index)
            }
        }
    }

    /// Pushes a size or alignment.
    fn extent(&mut self, source: GenericArg, wants_align: bool) {
        match source {
            GenericArg::Known(index) => {
                let ct = self.known(index);
                let layout = self.program.types.layout(ct).unwrap();
                self.code.i64(if wants_align { layout.align } else { layout.size } as i64)
            }
            GenericArg::TablePart(table, index) => {
                self.push(table);
                self.code.op("i32.wrap_i64");
                self.code.mem("i64.load", 16 + 16 * index + if wants_align { 8 } else { 0 })
            }
            GenericArg::FromTable(_) => self.missing("the size of a whole table"),
        }
    }

    fn arguments(&self, all: &[GenericArg]) -> Vec<Ct> {
        all.iter()
            .map(|it| match it {
                GenericArg::Known(index) => self.known(*index),
                _ => panic!("a function's argument comes from a table"),
            })
            .collect()
    }

    /// The function, if it is known when compiling.
    fn callee(&mut self, target: &FunctionRef) -> Option<u32> {
        match target {
            FunctionRef::Function(id, all) => {
                let arguments = self.arguments(all);
                Some(self.program.instance(*id, arguments))
            }
            FunctionRef::Method(GenericArg::Known(index), _, method, more) => {
                let witness = self.known(*index);
                let (id, mut arguments) = self.program.types.method(witness, *method)?;
                arguments.extend(self.arguments(more));
                Some(self.program.instance(id, arguments))
            }
            _ => None,
        }
    }

    /// Pushes a function's number for `call_indirect`, as an `i64`.
    fn function_number(&mut self, target: &FunctionRef) {
        if let Some(f) = self.callee(target) {
            let slot = self.program.slot(f);
            return self.code.i64(slot as i64);
        }
        match target {
            FunctionRef::Method(source, _, index, more) if more.is_empty() => {
                self.table(*source);
                self.code.mem("i32.load", 0);
                self.code.mem("i64.load", 8 * index)
            }
            FunctionRef::Method(GenericArg::Known(_), ..) => {
                self.program.count("a method whose types nest too deeply");
                self.code.i32(AbortKind::TypeOverflow as i32);
                self.code.call(ABORT);
                self.code.op("unreachable")
            }
            FunctionRef::Method(..) => self.missing("a generic method of a table"),
            FunctionRef::Indirect(pointer) => self.push(*pointer),
            FunctionRef::IndirectC(_) => self.missing("a call of a C function"),
            FunctionRef::Function(..) => unreachable!(),
        }
    }

    fn call_function(&mut self, target: Local, name: &FunctionRef, arguments: &[Operand]) {
        let known = self.callee(name);
        let index = if known.is_none() {
            self.function_number(name);
            let it = self.temp(V::I32);
            self.code.op("i32.wrap_i64");
            self.code.set(it);
            Some(it)
        } else {
            None
        };
        let mut values = Vec::new();
        for argument in arguments {
            self.push(*argument);
            values.extend(self.rep(*argument).values());
        }
        let (_, rep, home) = self.var(target);
        let mut results = rep.values().to_vec();
        if let Home::Memory(at) = home {
            self.push_at(at);
            values.push(V::I32);
            results.clear();
        }
        match (known, index) {
            (Some(f), _) => self.code.call(f),
            (_, Some(index)) => {
                self.code.get(index);
                let ty = self.program.module.ty((values, results));
                self.code.call_indirect(ty)
            }
            _ => unreachable!(),
        }
        self.finish(target)
    }

    /// Takes a scalar for a variable from the stack.
    fn finish(&mut self, target: Local) {
        if let (_, rep, Home::Locals(first)) = self.var(target) {
            (0..rep.values().len() as u32).rev().for_each(|i| self.code.set(first + i))
        }
    }

    // ---- Statements

    fn body(&mut self, body: &Body) {
        for statement in body {
            self.dead = false;
            self.statement(statement);
            if self.dead {
                break;
            }
        }
    }

    fn inner(&mut self, body: &Body) {
        self.depth += 1;
        self.body(body);
        self.depth -= 1;
        self.dead = false;
    }

    fn statement(&mut self, statement: &Statement) {
        let frame_at = self.frame_at;
        match statement {
            Statement::Assign(target, rvalue) => {
                let (ct, _, home) = self.var(*target);
                let to = match home {
                    Home::Memory(at) => Some(at),
                    Home::Locals(_) => None,
                };
                self.evaluate(rvalue, ct, to);
                self.finish(*target)
            }
            Statement::Store(place, source) => {
                let (at, _) = self.place(place);
                self.put(*source, at)
            }
            Statement::Vector(target, op) => {
                let (ct, _, home) = self.var(*target);
                let to = match home {
                    Home::Memory(at) => Some(at),
                    Home::Locals(_) => None,
                };
                self.vector(op, ct, to);
                self.finish(*target)
            }
            Statement::Bulk(target, op, sources) => {
                self.program.count(&format!("Bulk {op:?}"));
                self.push_index(sources[0]);
                self.push_index(sources[1]);
                self.push_index(sources[2]);
                match op {
                    BulkOp::CopyBytes | BulkOp::CopyNonoverlapping => self.code.op("memory.copy"),
                    BulkOp::FillBytes => self.code.op("memory.fill"),
                    BulkOp::CompareBytes => self.call("compare_bytes"),
                }
                self.finish(*target)
            }
            Statement::Call(target, name, arguments) => self.call_function(*target, name, arguments),
            Statement::ReadConstant(target, source, _, index) => self.read_constant(*target, *source, *index),
            Statement::WithStorage(target, ty, body) => {
                let ct = self.concrete(*ty);
                let layout = self.program.types.layout(ct).unwrap();
                // One without a size still has an address of its own alignment.
                let at = self.room(layout.size.max(1), layout.align);
                self.push_at(at);
                self.code.op("i64.extend_i32_u");
                self.finish(*target);
                self.body(body);
                self.frame_at = frame_at;
                return;
            }
            Statement::WithWitness(..) => {
                self.missing("WithWitness");
                self.dead = true;
            }
            Statement::Cond(condition, on_true, on_false) => {
                self.push(*condition);
                self.end_statement(frame_at);
                self.code.if_();
                self.inner(on_true);
                if !on_false.is_empty() {
                    self.code.op("else");
                    self.inner(on_false);
                }
                self.code.op("end");
                return;
            }
            Statement::Switch(source, arms, otherwise) => return self.switch(*source, arms, otherwise),
            Statement::Block(body) | Statement::Loop(body) => {
                let repeats = matches!(statement, Statement::Loop(_));
                if repeats { self.code.loop_() } else { self.code.block() }
                self.scopes.push(self.depth + 1);
                self.depth += 1;
                self.body(body);
                if repeats && !self.dead {
                    self.code.br(0);
                }
                self.dead = false;
                self.depth -= 1;
                self.scopes.pop();
                self.code.op("end");
                return;
            }
            Statement::Exit(count) => {
                let label = self.scopes[self.scopes.len() - 1 - *count as usize];
                self.code.br(self.depth - label);
                self.dead = true;
            }
            Statement::Return(source) => {
                if self.result == Rep::Mem {
                    let to = At { base: self.out, offset: 0 };
                    if let Operand::Copy(_) = source {
                        let from = self.at(*source);
                        self.copy(to, from, self.result_size);
                    }
                } else {
                    self.push(*source);
                }
                self.restore();
                self.code.op("return");
                self.dead = true;
            }
            Statement::Label(_) => {}
            Statement::Abort(kind) => {
                self.code.i32(*kind as i32);
                self.code.call(ABORT);
                self.code.op("unreachable");
                self.dead = true;
            }
            Statement::Unreachable => {
                self.code.op("unreachable");
                self.dead = true;
            }
        }
        self.end_statement(frame_at);
    }

    /// Gives the frame back.
    fn restore(&mut self) {
        self.code.get(self.saved);
        self.code.global_set(SP);
    }

    fn switch(&mut self, source: Operand, arms: &[Arm], otherwise: &Body) {
        let frame_at = self.frame_at;
        let ty = self.scalar_of(source);
        let rep = rep_of(ty);
        self.push(source);
        let all = self.save(rep);
        for _ in 0..arms.len() + 2 {
            self.code.block();
        }
        // From within: each arm in order, then the rest, then the end.
        let count = arms.len() as u32;
        let keys: Vec<(u128, u32)> =
            arms.iter().enumerate().flat_map(|(i, it)| it.keys.iter().map(move |key| (*key, i as u32))).collect();
        let most = keys.iter().map(|it| it.0).max().unwrap_or(0);
        if keys.len() >= 4 && most < 4 * keys.len() as u128 + 16 && rep != Rep::I128 {
            let mut depths = vec![count; most as usize + 1];
            // The first arm that has a key is the one taken.
            keys.iter().rev().for_each(|(key, arm)| depths[*key as usize] = *arm);
            self.code.get(all[0]);
            if rep == Rep::I64 {
                self.code.i64(most as i64);
                self.code.op("i64.gt_u");
                self.code.br_if(count);
                self.code.get(all[0]);
                self.code.op("i32.wrap_i64");
            }
            self.code.br_table(&depths, count);
        } else {
            for (key, arm) in keys {
                self.get_all(&all);
                self.number(ty, key);
                self.compare(Kind::of(ty), "eq");
                self.code.br_if(arm);
            }
            self.code.br(count);
        }
        self.end_statement(frame_at);
        self.code.op("end");
        for (i, arm) in arms.iter().enumerate() {
            // What is still open around an arm: the later arms, the rest and the end.
            let around = count - i as u32 + 1;
            self.depth += around;
            self.body(&arm.body);
            self.depth -= around;
            if !self.dead {
                self.code.br(around - 1);
            }
            self.dead = false;
            self.code.op("end");
        }
        self.inner(otherwise);
        self.code.op("end");
    }

    fn read_constant(&mut self, target: Local, source: GenericArg, index: u32) {
        let (ct, rep, home) = self.var(target);
        let from = match source {
            GenericArg::Known(witness) => {
                let witness = self.known(witness);
                let address = match self.program.types.constant(witness, index) {
                    ConstantAt::Static(id) => self.program.static_address(id),
                    ConstantAt::Number(number) => {
                        self.code.i64(number as i64);
                        return self.finish(target);
                    }
                };
                self.code.i32(address as i32);
                let base = self.temp(V::I32);
                self.code.set(base);
                At { base, offset: 0 }
            }
            _ => {
                self.table(source);
                self.code.mem("i32.load", 8);
                self.code.mem("i32.load", 8 * index);
                let base = self.temp(V::I32);
                self.code.set(base);
                At { base, offset: 0 }
            }
        };
        if let Home::Memory(to) = home {
            let size = self.program.types.size(ct);
            return self.copy(to, from, size);
        }
        if rep != Rep::None {
            let ty = self.program.types.as_scalar(ct).unwrap();
            self.load(ty, from);
        }
        self.finish(target)
    }

    // ---- Rvalues

    /// Pushes a scalar, or writes another value to `to`.
    pub fn evaluate(&mut self, rvalue: &Rvalue, ct: Ct, to: Option<At>) {
        if self.program.counts.is_some() {
            self.count_rvalue(rvalue);
        }
        match rvalue {
            Rvalue::Operand(source) => self.give(*source, to),
            Rvalue::Unary(op, ty, source) => {
                let ty = self.scalar(*ty);
                self.push(*source);
                self.unary(*op, ty)
            }
            Rvalue::Binary(op, ty, left, right) => {
                let ty = self.scalar(*ty);
                self.push(*left);
                self.push(*right);
                let other = self.scalar_of(*right);
                self.binary(*op, ty, other)
            }
            Rvalue::MulAdd(_, ty, a, b, c) => {
                let ty = self.scalar(*ty);
                let _ = (a, b, c);
                self.missing(&format!("a fused multiply-add of {ty:?}"))
            }
            Rvalue::Cast(from, to, source)
            | Rvalue::TruncatingCast(from, to, source)
            | Rvalue::BitCast(from, to, source)
            | Rvalue::RoundingCast(_, from, to, source)
            | Rvalue::SaturatingCast(from, to, source) => {
                let (from, to) = (self.scalar(*from), self.scalar(*to));
                self.push(*source);
                match rvalue {
                    Rvalue::SaturatingCast(..) => self.saturating_cast(from, to),
                    Rvalue::BitCast(..) => self.bit_cast(from, to),
                    _ => self.cast(from, to),
                }
            }
            Rvalue::ChooseBits(_, source) => self.push(*source),
            Rvalue::Construct(_, variant, sources) => {
                let Some(to) = to else { return };
                for (i, source) in sources.iter().enumerate() {
                    let (offset, _) = self.program.field(ct, *variant, i as u64);
                    self.put(*source, to.plus(offset));
                }
                let layout = self.program.types.layout(ct).unwrap();
                if let Some(Some(tag)) = layout.tags.get(*variant as usize) {
                    let at = to.plus(layout.tag_offset);
                    self.code.get(at.base);
                    let op = match layout.tag_size {
                        1 => "i32.store8",
                        2 => "i32.store16",
                        4 => "i32.store",
                        _ => "i64.store",
                    };
                    if layout.tag_size == 8 {
                        self.code.i64(*tag as i64)
                    } else {
                        self.code.i32(*tag as i32)
                    }
                    self.code.mem(op, at.offset)
                }
            }
            Rvalue::Extract(source, variant, index) => {
                if self.program.rep(ct) == Rep::None {
                    return;
                }
                let own = self.type_of(*source);
                let (offset, _) = self.program.field(own, *variant, *index as u64);
                let from = self.at(*source).plus(offset);
                self.fetch(ct, from, to)
            }
            Rvalue::VariantOf(source) => {
                let own = self.type_of(*source);
                let at = if self.program.rep(own) == Rep::Mem {
                    self.at(*source)
                } else {
                    At { base: 0, offset: 0 }
                };
                self.variant_from(at, own)
            }
            Rvalue::Load(place) => {
                let (from, _) = self.place(place);
                self.fetch(ct, from, to)
            }
            Rvalue::AddressOf(place) => self.address(place),
            Rvalue::VariantAt(place) => {
                let (at, own) = self.place(place);
                self.variant_from(at, own)
            }
            Rvalue::SizeOf(ty) | Rvalue::AlignOf(ty) => {
                let own = self.concrete(*ty);
                let layout = self.program.types.layout(own).unwrap();
                let is_size = matches!(rvalue, Rvalue::SizeOf(_));
                self.code.i64(if is_size { layout.size } else { layout.align } as i64)
            }
            Rvalue::SizeFrom(source) => self.extent(*source, false),
            Rvalue::AlignFrom(source) => self.extent(*source, true),
            Rvalue::ConstValue(index) => {
                let number = self.program.types.number(self.known(*index));
                self.code.i64(number as i64)
            }
            Rvalue::IsSame(GenericArg::Known(a), GenericArg::Known(b)) => {
                let same = self.known(*a) == self.known(*b);
                self.code.i32(same as i32)
            }
            Rvalue::IsSame(a, b) => {
                self.table(*a);
                self.table(*b);
                self.code.op("i32.eq")
            }
            Rvalue::FunctionPointer(target) => self.function_number(target),
            Rvalue::CFunctionPointer(_) => self.missing("a pointer to a C function"),
            Rvalue::TablePointer(index) => {
                let at = self.program.table(self.known(*index));
                self.code.i64(at as i64)
            }
            Rvalue::StaticPointer(id) | Rvalue::ThreadLocalPointer(id) => {
                let at = self.program.static_address(*id);
                self.code.i64(at as i64)
            }
            Rvalue::Intrinsic(name, sources) => self.intrinsic(name, sources, ct, to),
        }
    }

    fn variant_from(&mut self, at: At, ct: Ct) {
        match self.program.types.con(ct) {
            Con::Instance(..) => self.variant(at, ct),
            _ => self.code.i32(0),
        }
    }

    /// Gives what is in memory.
    pub fn fetch(&mut self, ct: Ct, from: At, to: Option<At>) {
        match self.program.rep(ct) {
            Rep::None => {}
            Rep::Mem => {
                let size = self.program.types.size(ct);
                self.copy(to.unwrap(), from, size)
            }
            _ => {
                let ty = self.program.types.as_scalar(ct).unwrap();
                self.load(ty, from)
            }
        }
    }

    pub fn give(&mut self, source: Operand, to: Option<At>) {
        match to {
            Some(to) => self.put(source, to),
            None => self.push(source),
        }
    }

    fn intrinsic(&mut self, name: &Intrinsic, sources: &[Operand], ct: Ct, to: Option<At>) {
        match name {
            Intrinsic::Wide(op, _) => {
                let ty = self.scalar_of(sources[0]);
                let (first, _) = self.program.field(ct, 0, 0);
                let (second, _) = self.program.field(ct, 0, 1);
                let to = to.unwrap();
                self.wide(*op, ty, sources, to.plus(first), to.plus(second))
            }
            Intrinsic::FunnelShl | Intrinsic::FunnelShr => {
                let ty = self.scalar_of(sources[0]);
                self.funnel(matches!(name, Intrinsic::FunnelShl), ty, sources)
            }
            Intrinsic::Select(_) => match self.rep(sources[1]) {
                Rep::None => {}
                Rep::Mem => {
                    let size = self.program.types.size(ct);
                    self.push(sources[1]);
                    self.push(sources[2]);
                    self.push(sources[0]);
                    self.code.op("select");
                    let base = self.temp(V::I32);
                    self.code.set(base);
                    self.copy(to.unwrap(), At { base, offset: 0 }, size)
                }
                rep => {
                    self.push(sources[1]);
                    let a = self.save(rep);
                    self.push(sources[2]);
                    let b = self.save(rep);
                    self.push(sources[0]);
                    let condition = self.save(Rep::I32);
                    for (a, b) in a.iter().zip(&b) {
                        self.get_all(&[*a, *b, condition[0]]);
                        self.code.op("select")
                    }
                }
            },
            Intrinsic::Repeat(_) => {
                let Some(to) = to else { return };
                let Con::Array(element, count) = *self.program.types.con(ct) else { panic!("not an array") };
                let step = self.program.types.size(element);
                if let Operand::Constant(_, 0) = sources[0] {
                    self.push_at(to);
                    self.code.i32(0);
                    self.code.i32((step * count) as i32);
                    self.code.op("memory.fill");
                } else if step == 1 && self.program.rep(element) == Rep::I32 {
                    self.push_at(to);
                    self.push(sources[0]);
                    self.code.i32(count as i32);
                    self.code.op("memory.fill");
                } else if count <= 4 {
                    (0..count).for_each(|i| self.put(sources[0], to.plus(i * step)));
                } else {
                    let index = self.temp(V::I32);
                    self.start_count(index);
                    self.code.get(index);
                    let at = self.indexed(to, step);
                    self.put(sources[0], at);
                    self.end_count(index, count)
                }
            }
            Intrinsic::BlackBox(_) => self.give(sources[0], to),
            Intrinsic::Transmute(from, _) => {
                let from = self.concrete(*from);
                self.transmute(sources[0], from, ct, to)
            }
            Intrinsic::Prefetch | Intrinsic::SpinLoop | Intrinsic::Fence | Intrinsic::Wake => {}
            Intrinsic::Offset => {
                self.push(sources[0]);
                self.push(sources[1]);
                self.code.op("i64.add")
            }
            Intrinsic::Distance => {
                self.push(sources[0]);
                self.push(sources[1]);
                self.code.op("i64.sub")
            }
            Intrinsic::Addr | Intrinsic::ExposeProvenance | Intrinsic::WithExposedProvenance => {
                self.push(sources[0])
            }
            Intrinsic::WithAddr => self.push(sources[1]),
            Intrinsic::MapPages => {
                self.push(sources[0]);
                self.call("map_pages")
            }
            Intrinsic::UnmapPages => {
                self.push(sources[0]);
                self.push(sources[1]);
                self.call("unmap_pages")
            }
            Intrinsic::RemapPages => {
                sources.iter().for_each(|it| self.push(*it));
                self.call("remap_pages")
            }
            // There is one thread, so these need no more than their order.
            Intrinsic::AtomicLoad(_, ty) => {
                let ty = self.scalar(*ty);
                self.push(sources[0]);
                let at = self.base();
                self.load(ty, at)
            }
            Intrinsic::AtomicStore(_, ty) => {
                let ty = self.scalar(*ty);
                self.push(sources[0]);
                let at = self.base();
                self.push(sources[1]);
                self.store(ty, at)
            }
            Intrinsic::Swap(_, ty) => {
                let ty = self.scalar(*ty);
                self.push(sources[0]);
                let at = self.base();
                self.load(ty, at);
                self.push(sources[1]);
                self.store(ty, at)
            }
            Intrinsic::CompareExchange(_, ty) => {
                let ty = self.scalar(*ty);
                self.push(sources[0]);
                let at = self.base();
                self.load(ty, at);
                let old = self.save(rep_of(ty));
                self.get_all(&old);
                self.push(sources[1]);
                self.compare(Kind::of(ty), "eq");
                self.code.if_();
                self.push(sources[2]);
                self.store(ty, at);
                self.code.op("end");
                self.get_all(&old)
            }
            Intrinsic::Fetch(op, _, ty) => {
                let ty = self.scalar(*ty);
                self.push(sources[0]);
                let at = self.base();
                self.load(ty, at);
                let old = self.save(rep_of(ty));
                self.get_all(&old);
                self.push(sources[1]);
                self.binary(*op, ty, ty);
                self.store(ty, at);
                self.get_all(&old)
            }
            // The library then does without.
            Intrinsic::Spawn => self.code.i32(0),
            Intrinsic::Wait => {
                // Nobody else could change the number, so waiting for it would never end.
                if sources.len() == 2 {
                    self.push(sources[0]);
                    let at = self.base();
                    self.load(Ty::Int(IntTy::U32), at);
                    self.push(sources[1]);
                    self.code.op("i32.eq");
                    self.code.if_();
                    self.missing("waiting for another thread");
                    self.code.op("end");
                }
            }
            Intrinsic::SystemCall(name) => {
                self.program.count(&format!("system call {}", name.0));
                self.code.i32(system_call_number(&name.0));
                for i in 0..6 {
                    let Some(source) = sources.get(i) else {
                        self.code.i64(0);
                        continue;
                    };
                    let ty = self.scalar_of(*source);
                    self.push(*source);
                    self.cast(ty, Ty::Int(IntTy::I64))
                }
                self.code.call(SYSTEM_CALL)
            }
        }
    }

    pub fn transmute(&mut self, source: Operand, from: Ct, ct: Ct, to: Option<At>) {
        let (old, new) = (self.program.rep(from), self.program.rep(ct));
        if from == ct || (old == Rep::I64 && new == Rep::I64) || new == Rep::None {
            return if new == Rep::None { } else { self.give(source, to) };
        }
        match (old, to) {
            (_, Some(to)) => self.put(source, to),
            (Rep::Mem, None) => {
                let at = self.at(source);
                self.fetch(ct, at, None)
            }
            _ => {
                let at = self.room(16, 16);
                self.put(source, at);
                self.fetch(ct, at, None)
            }
        }
    }

    // ---- Counting loops

    pub fn start_count(&mut self, index: u32) {
        self.code.i32(0);
        self.code.set(index);
        self.code.loop_()
    }

    pub fn end_count(&mut self, index: u32, count: u64) {
        self.code.get(index);
        self.code.i32(1);
        self.code.op("i32.add");
        self.code.tee(index);
        self.code.i32(count as i32);
        self.code.op("i32.lt_u");
        self.code.br_if(0);
        self.code.op("end")
    }

    /// Does `each` for every lane. It gets the address of its lane in `to`.
    pub fn each_lane(&mut self, count: u64, each: impl FnOnce(&mut Self, u32)) {
        let index = self.temp(V::I32);
        self.start_count(index);
        let outer = self.lane.replace(index);
        each(self, index);
        self.lane = outer;
        self.end_count(index, count)
    }

    pub fn without_lanes<T>(&mut self, each: impl FnOnce(&mut Self) -> T) -> T {
        let outer = self.lane.take();
        let result = each(self);
        self.lane = outer;
        result
    }

    fn count_rvalue(&mut self, rvalue: &Rvalue) {
        let what = match rvalue {
            Rvalue::Unary(op, ty, _) => format!("{op:?} {:?}", self.scalar(*ty)),
            Rvalue::Binary(op, ty, ..) => format!("{op:?} {:?}", self.scalar(*ty)),
            Rvalue::Intrinsic(Intrinsic::SystemCall(_), _) => "SystemCall".into(),
            Rvalue::Intrinsic(name, _) => {
                let text = format!("{name:?}");
                format!("Intrinsic {}", text.split("Term").next().unwrap())
            }
            _ => {
                let text = format!("{rvalue:?}");
                text.split(['(', ' ']).next().unwrap().to_string()
            }
        };
        self.program.count(&what)
    }
}

/// Linux's numbers on x86-64, which the host uses for names. The host answers the rest with ENOSYS.
fn system_call_number(name: &str) -> i32 {
    match name {
        "report" => -1,
        "read" => 0,
        "write" => 1,
        "close" => 3,
        "fstat" => 5,
        "lseek" => 8,
        "pread64" => 17,
        "pwrite64" => 18,
        "nanosleep" => 35,
        "getpid" => 39,
        "ftruncate" => 77,
        "getcwd" => 79,
        "getdents64" => 217,
        "clock_gettime" => 228,
        "exit_group" => 231,
        "openat" => 257,
        "mkdirat" => 258,
        "newfstatat" => 262,
        "unlinkat" => 263,
        "renameat2" => 316,
        "getrandom" => 318,
        _ => 100_000,
    }
}

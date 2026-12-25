// SPDX-License-Identifier: Apache-2.0
// Added in the ispacex/rattle fork; not part of the upstream release.

//! Writes WebAssembly's binary format, and assembles the small routines of `runtime.rs` from text.

use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum V {
    I32,
    I64,
    F32,
    F64,
}

impl V {
    pub fn byte(self) -> u8 {
        match self {
            V::I32 => 0x7f,
            V::I64 => 0x7e,
            V::F32 => 0x7d,
            V::F64 => 0x7c,
        }
    }
}

pub fn uleb(out: &mut Vec<u8>, mut n: u64) {
    loop {
        let byte = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

pub fn sleb(out: &mut Vec<u8>, mut n: i64) {
    loop {
        let byte = (n & 0x7f) as u8;
        n >>= 7;
        if (n == 0 && byte & 0x40 == 0) || (n == -1 && byte & 0x40 != 0) {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

pub type Sig = (Vec<V>, Vec<V>);

pub struct Func {
    pub ty: u32,
    pub locals: Vec<V>,
    pub code: Vec<u8>,
    pub name: String,
}

#[derive(Default)]
pub struct Module {
    types: Vec<Sig>,
    type_ids: HashMap<Sig, u32>,
    pub imports: Vec<(String, String, u32)>,
    pub funcs: Vec<Option<Func>>,
    pub globals: Vec<(V, i64)>,
    pub exports: Vec<(String, u8, u32)>,
    pub table: Vec<u32>,
    pub data: Vec<(u32, Vec<u8>)>,
    pub pages: u32,
}

fn section(out: &mut Vec<u8>, id: u8, body: Vec<u8>) {
    out.push(id);
    uleb(out, body.len() as u64);
    out.extend(body);
}

fn name(out: &mut Vec<u8>, s: &str) {
    uleb(out, s.len() as u64);
    out.extend(s.as_bytes());
}

impl Module {
    pub fn ty(&mut self, sig: Sig) -> u32 {
        if let Some(id) = self.type_ids.get(&sig) {
            return *id;
        }
        let id = self.types.len() as u32;
        self.types.push(sig.clone());
        self.type_ids.insert(sig, id);
        id
    }

    /// `first` is the index of the first defined function: imports are numbered before, and there may be no
    /// more of them than that. Unused numbers are filled with a function that traps.
    pub fn finish(&self, with_names: bool) -> Vec<u8> {
        let mut out = b"\0asm\x01\0\0\0".to_vec();
        let mut s = Vec::new();
        uleb(&mut s, self.types.len() as u64);
        for (params, results) in &self.types {
            s.push(0x60);
            uleb(&mut s, params.len() as u64);
            s.extend(params.iter().map(|v| v.byte()));
            uleb(&mut s, results.len() as u64);
            s.extend(results.iter().map(|v| v.byte()));
        }
        section(&mut out, 1, s);
        let mut s = Vec::new();
        uleb(&mut s, self.imports.len() as u64);
        for (module, field, ty) in &self.imports {
            name(&mut s, module);
            name(&mut s, field);
            s.push(0);
            uleb(&mut s, *ty as u64);
        }
        section(&mut out, 2, s);
        let mut s = Vec::new();
        uleb(&mut s, self.funcs.len() as u64);
        for func in &self.funcs {
            uleb(&mut s, func.as_ref().expect("a function was never written").ty as u64);
        }
        section(&mut out, 3, s);
        let mut s = vec![1, 0x70, 0];
        uleb(&mut s, self.table.len() as u64 + 1);
        section(&mut out, 4, s);
        let mut s = vec![1, 0];
        uleb(&mut s, self.pages as u64);
        section(&mut out, 5, s);
        let mut s = Vec::new();
        uleb(&mut s, self.globals.len() as u64);
        for (ty, start) in &self.globals {
            s.extend([ty.byte(), 1, if *ty == V::I32 { 0x41 } else { 0x42 }]);
            sleb(&mut s, *start);
            s.push(0x0b);
        }
        section(&mut out, 6, s);
        let mut s = Vec::new();
        uleb(&mut s, self.exports.len() as u64);
        for (field, kind, index) in &self.exports {
            name(&mut s, field);
            s.push(*kind);
            uleb(&mut s, *index as u64);
        }
        section(&mut out, 7, s);
        if !self.table.is_empty() {
            let mut s = vec![1, 0, 0x41, 1, 0x0b];
            uleb(&mut s, self.table.len() as u64);
            for f in &self.table {
                uleb(&mut s, *f as u64);
            }
            section(&mut out, 9, s);
        }
        let mut s = Vec::new();
        uleb(&mut s, self.funcs.len() as u64);
        for func in self.funcs.iter().flatten() {
            let mut body = Vec::new();
            let mut runs: Vec<(u32, V)> = Vec::new();
            for ty in &func.locals {
                match runs.last_mut() {
                    Some((count, last)) if last == ty => *count += 1,
                    _ => runs.push((1, *ty)),
                }
            }
            uleb(&mut body, runs.len() as u64);
            for (count, ty) in runs {
                uleb(&mut body, count as u64);
                body.push(ty.byte());
            }
            body.extend(&func.code);
            uleb(&mut s, body.len() as u64);
            s.extend(body);
        }
        section(&mut out, 10, s);
        let mut s = Vec::new();
        uleb(&mut s, self.data.len() as u64);
        for (address, bytes) in &self.data {
            s.extend([0, 0x41]);
            sleb(&mut s, *address as i32 as i64);
            s.push(0x0b);
            uleb(&mut s, bytes.len() as u64);
            s.extend(bytes);
        }
        section(&mut out, 11, s);
        if with_names {
            let mut names = Vec::new();
            uleb(&mut names, self.funcs.len() as u64);
            for (i, func) in self.funcs.iter().flatten().enumerate() {
                uleb(&mut names, (self.imports.len() + i) as u64);
                name(&mut names, &func.name);
            }
            let mut s = Vec::new();
            name(&mut s, "name");
            section(&mut s, 1, names);
            section(&mut out, 0, s);
        }
        out
    }
}

/// Instructions without operands of their own, by their usual names.
pub fn plain(op: &str) -> Option<&'static [u8]> {
    macro_rules! table { ($($name:literal $($byte:literal)+,)*) => {
        match op { $($name => Some(&[$($byte),+]),)* _ => None }
    } }
    table! {
        "unreachable" 0x00, "else" 0x05, "end" 0x0b, "return" 0x0f, "drop" 0x1a, "select" 0x1b,
        "i32.eqz" 0x45, "i32.eq" 0x46, "i32.ne" 0x47, "i32.lt_s" 0x48, "i32.lt_u" 0x49, "i32.gt_s" 0x4a,
        "i32.gt_u" 0x4b, "i32.le_s" 0x4c, "i32.le_u" 0x4d, "i32.ge_s" 0x4e, "i32.ge_u" 0x4f,
        "i64.eqz" 0x50, "i64.eq" 0x51, "i64.ne" 0x52, "i64.lt_s" 0x53, "i64.lt_u" 0x54, "i64.gt_s" 0x55,
        "i64.gt_u" 0x56, "i64.le_s" 0x57, "i64.le_u" 0x58, "i64.ge_s" 0x59, "i64.ge_u" 0x5a,
        "f32.eq" 0x5b, "f32.ne" 0x5c, "f32.lt" 0x5d, "f32.gt" 0x5e, "f32.le" 0x5f, "f32.ge" 0x60,
        "f64.eq" 0x61, "f64.ne" 0x62, "f64.lt" 0x63, "f64.gt" 0x64, "f64.le" 0x65, "f64.ge" 0x66,
        "i32.clz" 0x67, "i32.ctz" 0x68, "i32.popcnt" 0x69, "i32.add" 0x6a, "i32.sub" 0x6b, "i32.mul" 0x6c,
        "i32.div_s" 0x6d, "i32.div_u" 0x6e, "i32.rem_s" 0x6f, "i32.rem_u" 0x70, "i32.and" 0x71, "i32.or" 0x72,
        "i32.xor" 0x73, "i32.shl" 0x74, "i32.shr_s" 0x75, "i32.shr_u" 0x76, "i32.rotl" 0x77, "i32.rotr" 0x78,
        "i64.clz" 0x79, "i64.ctz" 0x7a, "i64.popcnt" 0x7b, "i64.add" 0x7c, "i64.sub" 0x7d, "i64.mul" 0x7e,
        "i64.div_s" 0x7f, "i64.div_u" 0x80, "i64.rem_s" 0x81, "i64.rem_u" 0x82, "i64.and" 0x83, "i64.or" 0x84,
        "i64.xor" 0x85, "i64.shl" 0x86, "i64.shr_s" 0x87, "i64.shr_u" 0x88, "i64.rotl" 0x89, "i64.rotr" 0x8a,
        "f32.abs" 0x8b, "f32.neg" 0x8c, "f32.ceil" 0x8d, "f32.floor" 0x8e, "f32.trunc" 0x8f, "f32.nearest" 0x90,
        "f32.sqrt" 0x91, "f32.add" 0x92, "f32.sub" 0x93, "f32.mul" 0x94, "f32.div" 0x95, "f32.min" 0x96,
        "f32.max" 0x97, "f32.copysign" 0x98,
        "f64.abs" 0x99, "f64.neg" 0x9a, "f64.ceil" 0x9b, "f64.floor" 0x9c, "f64.trunc" 0x9d, "f64.nearest" 0x9e,
        "f64.sqrt" 0x9f, "f64.add" 0xa0, "f64.sub" 0xa1, "f64.mul" 0xa2, "f64.div" 0xa3, "f64.min" 0xa4,
        "f64.max" 0xa5, "f64.copysign" 0xa6,
        "i32.wrap_i64" 0xa7, "i64.extend_i32_s" 0xac, "i64.extend_i32_u" 0xad,
        "f32.convert_i32_s" 0xb2, "f32.convert_i32_u" 0xb3, "f32.convert_i64_s" 0xb4, "f32.convert_i64_u" 0xb5,
        "f32.demote_f64" 0xb6, "f64.convert_i32_s" 0xb7, "f64.convert_i32_u" 0xb8, "f64.convert_i64_s" 0xb9,
        "f64.convert_i64_u" 0xba, "f64.promote_f32" 0xbb,
        "i32.reinterpret_f32" 0xbc, "i64.reinterpret_f64" 0xbd, "f32.reinterpret_i32" 0xbe,
        "f64.reinterpret_i64" 0xbf, "i32.extend8_s" 0xc0, "i32.extend16_s" 0xc1,
        "i32.trunc_sat_f32_s" 0xfc 0, "i32.trunc_sat_f32_u" 0xfc 1, "i32.trunc_sat_f64_s" 0xfc 2,
        "i32.trunc_sat_f64_u" 0xfc 3, "i64.trunc_sat_f32_s" 0xfc 4, "i64.trunc_sat_f32_u" 0xfc 5,
        "i64.trunc_sat_f64_s" 0xfc 6, "i64.trunc_sat_f64_u" 0xfc 7,
        "memory.copy" 0xfc 10 0 0, "memory.fill" 0xfc 11 0, "memory.size" 0x3f 0, "memory.grow" 0x40 0,
    }
}

pub fn access(op: &str) -> u8 {
    match op {
        "i32.load" => 0x28,
        "i64.load" => 0x29,
        "f32.load" => 0x2a,
        "f64.load" => 0x2b,
        "i32.load8_s" => 0x2c,
        "i32.load8_u" => 0x2d,
        "i32.load16_s" => 0x2e,
        "i32.load16_u" => 0x2f,
        "i64.load8_u" => 0x31,
        "i64.load16_u" => 0x33,
        "i64.load32_u" => 0x35,
        "i32.store" => 0x36,
        "i64.store" => 0x37,
        "f32.store" => 0x38,
        "f64.store" => 0x39,
        "i32.store8" => 0x3a,
        "i32.store16" => 0x3b,
        _ => panic!("no such access: {op}"),
    }
}

/// A function's code as it is written.
#[derive(Default)]
pub struct Code {
    pub bytes: Vec<u8>,
}

impl Code {
    pub fn op(&mut self, op: &str) {
        self.bytes.extend(plain(op).unwrap_or_else(|| panic!("no such instruction: {op}")));
    }
    /// Several, with spaces between.
    pub fn ops(&mut self, ops: &str) {
        ops.split_whitespace().for_each(|op| self.op(op));
    }
    fn with(&mut self, op: u8, n: u32) {
        self.bytes.push(op);
        uleb(&mut self.bytes, n as u64);
    }
    pub fn get(&mut self, local: u32) {
        self.with(0x20, local);
    }
    pub fn set(&mut self, local: u32) {
        self.with(0x21, local);
    }
    pub fn tee(&mut self, local: u32) {
        self.with(0x22, local);
    }
    pub fn global_get(&mut self, global: u32) {
        self.with(0x23, global);
    }
    pub fn global_set(&mut self, global: u32) {
        self.with(0x24, global);
    }
    pub fn br(&mut self, depth: u32) {
        self.with(0x0c, depth);
    }
    pub fn br_if(&mut self, depth: u32) {
        self.with(0x0d, depth);
    }
    pub fn br_table(&mut self, depths: &[u32], otherwise: u32) {
        self.with(0x0e, depths.len() as u32);
        depths.iter().chain([&otherwise]).for_each(|d| uleb(&mut self.bytes, *d as u64));
    }
    pub fn call(&mut self, f: u32) {
        self.with(0x10, f);
    }
    pub fn call_indirect(&mut self, ty: u32) {
        self.with(0x11, ty);
        self.bytes.push(0);
    }
    pub fn i32(&mut self, n: i32) {
        self.bytes.push(0x41);
        sleb(&mut self.bytes, n as i64);
    }
    pub fn i64(&mut self, n: i64) {
        self.bytes.push(0x42);
        sleb(&mut self.bytes, n);
    }
    pub fn f32(&mut self, bits: u32) {
        self.bytes.push(0x43);
        self.bytes.extend(bits.to_le_bytes());
    }
    pub fn f64(&mut self, bits: u64) {
        self.bytes.push(0x44);
        self.bytes.extend(bits.to_le_bytes());
    }
    pub fn mem(&mut self, op: &str, offset: u32) {
        self.bytes.extend([access(op), 0]);
        uleb(&mut self.bytes, offset as u64);
    }
    pub fn block(&mut self) {
        self.bytes.extend([0x02, 0x40]);
    }
    pub fn loop_(&mut self) {
        self.bytes.extend([0x03, 0x40]);
    }
    pub fn if_(&mut self) {
        self.bytes.extend([0x04, 0x40]);
    }
}

/// Assembles a routine from words: instructions; `=x`, `.x` and `:x` for `local.get`, `local.set` and
/// `local.tee`; `$g` and `!g` to read and write a global; numbers as `i64` and, after `#`, as `i32`; `block`,
/// `loop`, `if`; `br N`, `br_if N`; `call name`; `load+N` and the like for memory.
pub fn assemble(
    params: &[(&str, V)],
    locals: &[(&str, V)],
    text: &str,
    globals: &HashMap<&str, u32>,
    functions: &HashMap<&str, u32>,
) -> Vec<u8> {
    let names: Vec<&str> = params.iter().chain(locals).map(|it| it.0).collect();
    let local = |name: &str| {
        names.iter().position(|it| *it == name).unwrap_or_else(|| panic!("no local {name}")) as u32
    };
    let mut code = Code::default();
    let mut words = text.split_whitespace();
    while let Some(word) = words.next() {
        let mut number = || words.next().unwrap().parse::<u32>().unwrap();
        match word {
            "block" => code.block(),
            "loop" => code.loop_(),
            "if" => code.if_(),
            "br" => {
                let n = number();
                code.br(n)
            }
            "br_if" => {
                let n = number();
                code.br_if(n)
            }
            "call" => {
                let name = words.next().unwrap();
                code.call(*functions.get(name).unwrap_or_else(|| panic!("no routine {name}")))
            }
            _ if word.starts_with('=') => code.get(local(&word[1..])),
            _ if word.starts_with('.') => code.set(local(&word[1..])),
            _ if word.starts_with(':') => code.tee(local(&word[1..])),
            _ if word.starts_with('$') => code.global_get(globals[&word[1..]]),
            _ if word.starts_with('!') => code.global_set(globals[&word[1..]]),
            _ if word.starts_with('#') => code.i32(word[1..].parse::<i64>().unwrap() as i32),
            _ if word.parse::<i128>().is_ok() => code.i64(word.parse::<i128>().unwrap() as i64),
            _ if word.contains('+') => {
                let (op, offset) = word.split_once('+').unwrap();
                code.mem(op, offset.parse().unwrap());
            }
            _ => code.op(word),
        }
    }
    code.op("end");
    code.bytes
}

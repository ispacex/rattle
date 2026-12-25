// SPDX-License-Identifier: Apache-2.0
// Added in the ispacex/rattle fork; not part of the upstream release.

//! The whole program: its crates' items, and the instances, statics and tables that code asks for.

use crate::emit;
use crate::mir::*;
use crate::runtime;
use crate::types::*;
use crate::wasm::*;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::Rc;

/// How a value is held: in WebAssembly's locals, or in memory.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rep {
    None,
    I32,
    I64,
    I128,
    F32,
    F64,
    Mem,
}

impl Rep {
    pub fn values(self) -> &'static [V] {
        match self {
            Rep::None => &[],
            Rep::I32 | Rep::Mem => &[V::I32],
            Rep::I64 => &[V::I64],
            Rep::I128 => &[V::I64, V::I64],
            Rep::F32 => &[V::F32],
            Rep::F64 => &[V::F64],
        }
    }
}

pub fn rep_of(ty: Ty) -> Rep {
    match ty {
        Ty::Unit => Rep::None,
        Ty::Bool => Rep::I32,
        Ty::Usize | Ty::Isize | Ty::RawPointer | Ty::NonNull => Rep::I64,
        Ty::Int(it) => match int_width(it) {
            64 => Rep::I64,
            128 => Rep::I128,
            _ => Rep::I32,
        },
        Ty::Float(Format::Binary32) | Ty::MaybeNan(Format::Binary32) => Rep::F32,
        Ty::Float(Format::Binary64) | Ty::MaybeNan(Format::Binary64) => Rep::F64,
        Ty::Term(_) => unreachable!(),
    }
}

enum Work {
    Function(u32, Id, Vec<Ct>),
    Static(Id, u32),
    Table(Ct, u32),
}

/// Where the bounds of the program's arguments are, as compiler/base numbers it.
const INPUT_BOUNDS: Id = 2001;
const DATA_START: u32 = 4096;

pub struct Program {
    pub module: Module,
    pub types: Types,
    functions: HashMap<Id, Vec<u8>>,
    unpacked: HashMap<Id, Rc<Function>>,
    statics: HashMap<Id, Rc<Static>>,
    thread_locals: HashMap<Id, Rc<ThreadLocal>>,
    pub names: HashMap<Id, String>,
    pub routines: HashMap<&'static str, u32>,
    instances: HashMap<(Id, Vec<Ct>), u32>,
    slots: HashMap<u32, u32>,
    addresses: HashMap<Id, u32>,
    tables: HashMap<Ct, u32>,
    numbers: HashMap<u64, u32>,
    work: VecDeque<Work>,
    data_end: u32,
    /// What the emitter can't do yet and how often reachable code wants it. Such code traps.
    pub missing: BTreeMap<String, u32>,
    pub counts: Option<BTreeMap<String, u32>>,
}

impl Program {
    pub fn new(crates: Vec<Crate>, wants_counts: bool) -> Self {
        let mut module = Module::default();
        let routines = runtime::add(&mut module);
        let depth = crates.iter().map(|it| it.max_type_depth).max().unwrap_or(128);
        let mut it = Program {
            module,
            types: Types::new(depth),
            functions: HashMap::new(),
            unpacked: HashMap::new(),
            statics: HashMap::new(),
            thread_locals: HashMap::new(),
            names: HashMap::new(),
            routines,
            instances: HashMap::new(),
            slots: HashMap::new(),
            addresses: HashMap::new(),
            tables: HashMap::new(),
            numbers: HashMap::new(),
            work: VecDeque::new(),
            data_end: DATA_START,
            missing: BTreeMap::new(),
            counts: wants_counts.then(BTreeMap::new),
        };
        for own in crates {
            for (id, name, bytes) in own.functions {
                it.names.insert(id, name);
                it.functions.insert(id, bytes);
            }
            for (id, name, bytes) in own.declarations {
                it.names.insert(id, name);
                match unpack(&bytes) {
                    Declaration::Type(own) => drop(it.types.definitions.insert(id, Rc::new(own))),
                    Declaration::Impl(own) => drop(it.types.impls.insert(id, Rc::new(own))),
                    Declaration::ThreadLocal(own) => drop(it.thread_locals.insert(id, Rc::new(own))),
                    Declaration::Static(own) => drop(it.statics.insert(own.id, Rc::new(own))),
                }
            }
        }
        it
    }

    pub fn miss(&mut self, what: &str) {
        *self.missing.entry(what.into()).or_default() += 1;
    }

    pub fn count(&mut self, what: &str) {
        if let Some(counts) = &mut self.counts {
            *counts.entry(what.into()).or_default() += 1;
        }
    }

    pub fn rep(&mut self, ct: Ct) -> Rep {
        if let Some(ty) = self.types.as_scalar(ct) {
            return rep_of(ty);
        }
        if self.types.size(ct) == 0 { Rep::None } else { Rep::Mem }
    }

    pub fn function(&mut self, id: Id) -> Option<Rc<Function>> {
        if let Some(found) = self.unpacked.get(&id) {
            return Some(found.clone());
        }
        let found: Rc<Function> = Rc::new(unpack(self.functions.get(&id)?));
        self.unpacked.insert(id, found.clone());
        Some(found)
    }

    /// The number of an instance's function.
    pub fn instance(&mut self, id: Id, arguments: Vec<Ct>) -> u32 {
        let key = (id, arguments);
        if let Some(found) = self.instances.get(&key) {
            return *found;
        }
        let new = runtime::IMPORTS + self.module.funcs.len() as u32;
        self.module.funcs.push(None);
        self.instances.insert(key.clone(), new);
        self.work.push_back(Work::Function(new, id, key.1));
        new
    }

    /// The number that stands for a function in a pointer to it.
    pub fn slot(&mut self, function: u32) -> u32 {
        *self.slots.entry(function).or_insert_with(|| {
            self.module.table.push(function);
            self.module.table.len() as u32
        })
    }

    pub fn reserve(&mut self, size: u64, align: u64) -> u32 {
        let at = (self.data_end as u64).next_multiple_of(align.max(1));
        self.data_end = u32::try_from(at + size).expect("too many statics");
        at as u32
    }

    pub fn static_address(&mut self, id: Id) -> u32 {
        if let Some(found) = self.addresses.get(&id) {
            return *found;
        }
        let at = if id == INPUT_BOUNDS {
            self.reserve(48, 8)
        } else if let Some(own) = self.thread_locals.get(&id).cloned() {
            // There is one thread, and they all start as zeros.
            let env = self.types.environment(&own.terms, &[]);
            let ct = self.types.resolve(&env, own.ty).unwrap();
            let layout = self.types.layout(ct).unwrap();
            self.reserve(layout.size, layout.align)
        } else {
            let own = self.statics.get(&id).unwrap_or_else(|| panic!("no static {id:x}")).clone();
            let env = self.types.environment(&own.terms, &[]);
            let ct = self.types.resolve(&env, own.ty).unwrap();
            let layout = self.types.layout(ct).unwrap();
            let at = self.reserve(layout.size, layout.align.max(8));
            self.work.push_back(Work::Static(id, at));
            at
        };
        self.addresses.insert(id, at);
        at
    }

    /// The address of a word with this number.
    pub fn number_address(&mut self, number: u64) -> u32 {
        if let Some(found) = self.numbers.get(&number) {
            return *found;
        }
        let at = self.reserve(8, 8);
        self.module.data.push((at, number.to_le_bytes().to_vec()));
        self.numbers.insert(number, at);
        at
    }

    /// A witness's table: where its methods and its constants are listed, and then two words for each part,
    /// which are a type's size and alignment or another table's address.
    pub fn table(&mut self, witness: Ct) -> u32 {
        if let Some(found) = self.tables.get(&witness) {
            return *found;
        }
        let (own, _) = self.types.impl_of(witness);
        let words = 2 + 2 * own.parts.len() + own.methods.len() + own.constants.len();
        let at = self.reserve(8 * words as u64, 8);
        self.tables.insert(witness, at);
        self.work.push_back(Work::Table(witness, at));
        at
    }

    fn write_table(&mut self, witness: Ct, at: u32) {
        let (own, arguments) = self.types.impl_of(witness);
        let methods = at as u64 + 16 + 16 * own.parts.len() as u64;
        let mut words = vec![methods, methods + 8 * own.methods.len() as u64];
        if arguments.len() != own.generics.parameter_count as usize {
            // One that still waits for arguments. Nothing can be read from it but who it is.
            return;
        }
        for i in 0..own.parts.len() {
            let part = self.types.part(witness, i as u32);
            words.extend(match part {
                None => [0, 0],
                Some(part) if matches!(self.types.con(part), Con::Witness(..)) => [self.table(part) as u64, 0],
                Some(part) => self.types.layout(part).map_or([0, 0], |it| [it.size, it.align]),
            });
        }
        for i in 0..own.methods.len() {
            let method = self.types.method(witness, i as u32);
            words.push(match method {
                Some((id, all))
                    if self
                        .function(id)
                        .is_some_and(|it| it.generics.parameter_count as usize == all.len()) =>
                {
                    let f = self.instance(id, all);
                    self.slot(f) as u64
                }
                _ => 0,
            });
        }
        for i in 0..own.constants.len() {
            let address = match self.types.constant(witness, i as u32) {
                ConstantAt::Static(id) => self.static_address(id),
                ConstantAt::Number(n) => self.number_address(n),
            };
            words.push(address as u64);
        }
        self.module.data.push((at, words.iter().flat_map(|it| it.to_le_bytes()).collect()));
    }

    fn write_static(&mut self, id: Id, at: u32) {
        let own = self.statics[&id].clone();
        let env = self.types.environment(&own.terms, &[]);
        let ct = self.types.resolve(&env, own.ty).unwrap();
        let mut bytes = vec![0; self.types.size(ct) as usize];
        self.encode(&env, &own.initial, &mut bytes, 0);
        // Leading and trailing zeros needn't be written.
        let Some(first) = bytes.iter().position(|it| *it != 0) else { return };
        let last = bytes.iter().rposition(|it| *it != 0).unwrap();
        self.module.data.push((at + first as u32, bytes[first..=last].to_vec()));
    }

    fn encode(&mut self, env: &Env, constant: &Constant, out: &mut [u8], at: usize) {
        let mut put = |n: u128, size: usize| out[at..at + size].copy_from_slice(&n.to_le_bytes()[..size]);
        match constant {
            Constant::Scalar(ty, bits) => {
                let ct = self.types.resolve(env, *ty).unwrap();
                // Of a type that isn't a scalar, only uninitialized bytes are written so.
                if self.types.as_scalar(ct).is_some() {
                    put(*bits, self.types.size(ct) as usize)
                }
            }
            Constant::Function(id, all) => {
                let arguments = all.iter().map(|i| env[*i as usize].unwrap()).collect();
                let f = self.instance(*id, arguments);
                put(self.slot(f) as u128, 8)
            }
            Constant::Table(i) => put(self.table(env[*i as usize].unwrap()) as u128, 8),
            Constant::Static(id, offset) => put(self.static_address(*id) as u128 + *offset as u128, 8),
            Constant::Aggregate(ty, variant, fields) => {
                let ct = self.types.resolve(env, *ty).unwrap();
                match fields {
                    Constants::Bytes(bytes) => {
                        for (i, byte) in bytes.iter().enumerate() {
                            let (offset, _) = self.field(ct, *variant, i as u64);
                            out[at + offset as usize] = *byte;
                        }
                    }
                    Constants::Listed(all) => {
                        for (i, field) in all.iter().enumerate() {
                            let (offset, _) = self.field(ct, *variant, i as u64);
                            self.encode(env, field, out, at + offset as usize);
                        }
                    }
                }
                let layout = self.types.layout(ct).unwrap();
                if let Some(Some(tag)) = layout.tags.get(*variant as usize) {
                    let start = at + layout.tag_offset as usize;
                    let size = layout.tag_size as usize;
                    out[start..start + size].copy_from_slice(&tag.to_le_bytes()[..size]);
                }
            }
            Constant::Repeat(ty, count, element) => {
                let ct = self.types.resolve(env, *ty).unwrap();
                let size = self.types.size(ct) as usize;
                if *count == 0 || size == 0 {
                    return;
                }
                let step = size / *count as usize;
                self.encode(env, &element.0, out, at);
                for i in 1..*count as usize {
                    out.copy_within(at..at + step, at + i * step);
                }
            }
        }
    }

    pub fn field(&mut self, ct: Ct, variant: u32, index: u64) -> (u64, Ct) {
        match *self.types.con(ct) {
            Con::Array(element, _) | Con::Simd(element, _) => (index * self.types.size(element), element),
            _ => {
                let layout = self.types.layout(ct).unwrap_or_else(|| panic!("no layout: {}", self.show(ct)));
                layout.variants[variant as usize][index as usize]
            }
        }
    }

    pub fn show(&self, ct: Ct) -> String {
        self.types.show(ct, &self.names)
    }

    fn run(&mut self) {
        while let Some(work) = self.work.pop_front() {
            match work {
                Work::Function(number, id, arguments) => {
                    let func = emit::function(self, id, &arguments);
                    self.module.funcs[(number - runtime::IMPORTS) as usize] = Some(func);
                }
                Work::Static(id, at) => self.write_static(id, at),
                Work::Table(witness, at) => self.write_table(witness, at),
            }
        }
    }

    /// Everything that these functions reach. The first is the program's `main`, if it has one.
    pub fn build(&mut self, main: Option<Id>, exports: &[(String, Id)], stack: u32) {
        if let Some(main) = main {
            let f = self.instance(main, Vec::new());
            let function = self.function(main).expect("no main");
            let result = self.types.resolve(&Rc::new(Vec::new()), function.result);
            let rep = result.map_or(Rep::None, |it| self.rep(it));
            let mut code = Code::default();
            code.call(f);
            match rep {
                Rep::I32 => {}
                Rep::None => code.i32(0),
                _ => panic!("main gives a {rep:?}"),
            }
            code.op("end");
            let ty = self.module.ty((vec![], vec![V::I32]));
            let number = runtime::IMPORTS + self.module.funcs.len() as u32;
            self.module.funcs.push(Some(Func { ty, locals: vec![], code: code.bytes, name: "start".into() }));
            self.module.exports.push(("start".into(), 0, number));
        }
        for (name, id) in exports {
            let f = self.instance(*id, Vec::new());
            self.module.exports.push((name.clone(), 0, f));
        }
        let bounds = self.static_address(INPUT_BOUNDS);
        self.run();
        let stack_start = self.data_end.next_multiple_of(16);
        let stack_end = (stack_start + stack).next_multiple_of(1 << 16);
        self.module.globals[runtime::SP as usize].1 = stack_end as i64;
        self.module.globals[runtime::STACK_LIMIT as usize].1 = stack_start as i64;
        self.module.globals[runtime::TOP as usize].1 = stack_end as i64;
        self.module.pages = stack_end >> 16;
        self.module.exports.push(("memory".into(), 2, 0));
        let map = self.routines["map_pages"];
        self.module.exports.push(("map_pages".into(), 0, map));
        let ty = self.module.ty((vec![], vec![V::I32]));
        let mut code = Code::default();
        code.i32(bounds as i32);
        code.op("end");
        let number = runtime::IMPORTS + self.module.funcs.len() as u32;
        let name = "input_bounds".to_string();
        self.module.funcs.push(Some(Func { ty, locals: vec![], code: code.bytes, name: name.clone() }));
        self.module.exports.push((name, 0, number));
    }

    pub fn instance_count(&self) -> usize {
        self.instances.len()
    }
    pub fn data_size(&self) -> u32 {
        self.data_end - DATA_START
    }
}

// SPDX-License-Identifier: Apache-2.0
// Added in the ispacex/rattle fork; not part of the upstream release.
// `arrange` follows rattle/logic/semantics/language/src/Layout/Rules.antt.

//! Concrete types, their layouts, and the environments that generic items are instantiated with.

use crate::mir::*;
use std::collections::HashMap;
use std::rc::Rc;

/// The index of an interned type, constant or witness.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct Ct(pub u32);

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Con {
    Scalar(Ty),
    Array(Ct, u64),
    Simd(Ct, u64),
    MaybeUninit(Ct),
    Instance(Id, Vec<Ct>),
    Const(u64),
    Witness(Id, Vec<Ct>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub start: u128,
    pub size: u128,
}

impl Range {
    fn end(self) -> u128 {
        self.start + self.size
    }
}

const fn range(start: u128, size: u128) -> Range {
    Range { start, size }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Niche {
    bytes: Range,
    numbers: Range,
}

const NO_NICHE: Niche = Niche { bytes: range(0, 0), numbers: range(0, 0) };

#[derive(Clone, Copy, Debug)]
struct Extent {
    size: u64,
    align: u64,
    inhabited: bool,
    niche: Niche,
}

#[derive(Debug)]
pub struct Layout {
    pub size: u64,
    pub align: u64,
    inhabited: bool,
    niche: Niche,
    /// By variant and then field. Those of arrays and vectors aren't listed.
    pub variants: Vec<Vec<(u64, Ct)>>,
    pub tag_offset: u64,
    pub tag_size: u64,
    pub tags: Vec<Option<u64>>,
    pub untagged: Option<u32>,
}

impl Layout {
    fn extent(&self) -> Extent {
        Extent { size: self.size, align: self.align, inhabited: self.inhabited, niche: self.niche }
    }
    fn plain(size: u64, align: u64, niche: Niche) -> Layout {
        Layout {
            size,
            align,
            inhabited: true,
            niche,
            variants: Vec::new(),
            tag_offset: 0,
            tag_size: 0,
            tags: Vec::new(),
            untagged: Some(0),
        }
    }
}

pub type Env = Rc<Vec<Option<Ct>>>;

pub fn int_width(ty: IntTy) -> u32 {
    match ty {
        IntTy::U8 | IntTy::I8 => 8,
        IntTy::U16 | IntTy::I16 => 16,
        IntTy::U32 | IntTy::I32 => 32,
        IntTy::U64 | IntTy::I64 => 64,
        IntTy::U128 | IntTy::I128 => 128,
    }
}

pub struct Types {
    pub all: Vec<Con>,
    depths: Vec<u32>,
    ids: HashMap<Con, Ct>,
    layouts: HashMap<Ct, Option<Rc<Layout>>>,
    impl_envs: HashMap<Ct, Env>,
    pub definitions: HashMap<Id, Rc<TypeDefinition>>,
    pub impls: HashMap<Id, Rc<Impl>>,
    pub max_depth: u32,
}

impl Types {
    pub fn new(max_depth: u32) -> Self {
        Types {
            all: Vec::new(),
            depths: Vec::new(),
            ids: HashMap::new(),
            layouts: HashMap::new(),
            impl_envs: HashMap::new(),
            definitions: HashMap::new(),
            impls: HashMap::new(),
            max_depth,
        }
    }

    /// `None` if the type nests too deeply.
    pub fn intern(&mut self, con: Con) -> Option<Ct> {
        if let Some(found) = self.ids.get(&con) {
            return Some(*found);
        }
        let depth = 1 + match &con {
            Con::Scalar(_) | Con::Const(_) => 0,
            Con::Array(it, _) | Con::Simd(it, _) | Con::MaybeUninit(it) => self.depths[it.0 as usize],
            Con::Instance(_, all) | Con::Witness(_, all) => {
                all.iter().map(|it| self.depths[it.0 as usize]).max().unwrap_or(0)
            }
        };
        if depth > self.max_depth {
            return None;
        }
        let new = Ct(self.all.len() as u32);
        self.all.push(con.clone());
        self.depths.push(depth);
        self.ids.insert(con, new);
        Some(new)
    }

    pub fn scalar(&mut self, ty: Ty) -> Ct {
        self.intern(Con::Scalar(ty)).unwrap()
    }

    pub fn con(&self, ct: Ct) -> &Con {
        &self.all[ct.0 as usize]
    }

    pub fn as_scalar(&self, ct: Ct) -> Option<Ty> {
        match self.con(ct) {
            Con::Scalar(ty) => Some(*ty),
            _ => None,
        }
    }

    pub fn resolve(&mut self, env: &Env, ty: Ty) -> Option<Ct> {
        match ty {
            Ty::Term(i) => env[i as usize],
            _ => Some(self.scalar(ty)),
        }
    }

    pub fn environment(&mut self, terms: &[Term], arguments: &[Ct]) -> Env {
        let mut env: Vec<Option<Ct>> = arguments.iter().map(|it| Some(*it)).collect();
        for term in terms {
            let value = self.term(&env, term);
            env.push(value);
        }
        Rc::new(env)
    }

    fn term(&mut self, env: &[Option<Ct>], term: &Term) -> Option<Ct> {
        let at = |i: &u32| env[*i as usize];
        let listed = |all: &Vec<u32>| all.iter().map(at).collect::<Option<Vec<Ct>>>();
        let mut ty = |types: &mut Self, ty: &Ty| match ty {
            Ty::Term(i) => env[*i as usize],
            _ => Some(types.scalar(*ty)),
        };
        let con = match term {
            Term::Type(it) => return ty(self, it),
            Term::FixedArray(it, n) => Con::Array(ty(self, it)?, *n),
            Term::FixedSimd(it, n) => Con::Simd(ty(self, it)?, *n as u64),
            Term::MaybeUninit(it) => Con::MaybeUninit(ty(self, it)?),
            Term::Named(id, all) => Con::Instance(*id, listed(all)?),
            Term::Const(n) => Con::Const(*n),
            Term::Array(it, n) => Con::Array(at(it)?, self.number(at(n)?)),
            Term::Simd(it, n) => Con::Simd(at(it)?, self.number(at(n)?)),
            Term::Impl(id, all) => Con::Witness(*id, listed(all)?),
            Term::Part(it, i) => return self.part(at(it)?, *i),
            Term::Apply(it, more) => {
                let Con::Witness(id, mut all) = self.con(at(it)?).clone() else {
                    panic!("applies {:?}", self.con(at(it)?));
                };
                all.extend(listed(more)?);
                Con::Witness(id, all)
            }
        };
        self.intern(con)
    }

    pub fn number(&self, ct: Ct) -> u64 {
        match self.con(ct) {
            Con::Const(n) => *n,
            other => panic!("not a number: {other:?}"),
        }
    }

    pub fn impl_of(&self, witness: Ct) -> (Rc<Impl>, Vec<Ct>) {
        let Con::Witness(id, arguments) = self.con(witness) else {
            panic!("not a witness: {:?}", self.con(witness));
        };
        let found = self.impls.get(id).unwrap_or_else(|| panic!("no impl {id:x}"));
        (found.clone(), arguments.clone())
    }

    pub fn impl_env(&mut self, witness: Ct) -> Env {
        if let Some(env) = self.impl_envs.get(&witness) {
            return env.clone();
        }
        let (found, arguments) = self.impl_of(witness);
        let env = self.environment(&found.generics.terms, &arguments);
        self.impl_envs.insert(witness, env.clone());
        env
    }

    pub fn part(&mut self, witness: Ct, index: u32) -> Option<Ct> {
        let (found, _) = self.impl_of(witness);
        self.impl_env(witness)[found.parts[index as usize] as usize]
    }

    /// A method's function and its arguments, as far as the witness gives them.
    pub fn method(&mut self, witness: Ct, index: u32) -> Option<(Id, Vec<Ct>)> {
        let (found, _) = self.impl_of(witness);
        let env = self.impl_env(witness);
        let method = &found.methods[index as usize];
        let arguments = method.arguments.iter().map(|i| env[*i as usize]).collect::<Option<_>>()?;
        Some((method.function, arguments))
    }

    /// Follows forwarded constants to where one is.
    pub fn constant(&mut self, mut witness: Ct, mut index: u32) -> ConstantAt {
        loop {
            let (found, arguments) = self.impl_of(witness);
            match found.constants[index as usize] {
                ImplConstant::InStatic(id) => return ConstantAt::Static(id),
                ImplConstant::Forwarded(parameter, _, inner) => {
                    witness = arguments[parameter as usize];
                    index = inner;
                }
                ImplConstant::ConstParameter(parameter) => {
                    return ConstantAt::Number(self.number(arguments[parameter as usize]));
                }
            }
        }
    }

    pub fn show(&self, ct: Ct, names: &HashMap<Id, String>) -> String {
        let list = |all: &Vec<Ct>| all.iter().map(|it| self.show(*it, names)).collect::<Vec<_>>().join(", ");
        let name = |id: &Id| names.get(id).cloned().unwrap_or_else(|| format!("{id:x}"));
        match self.con(ct) {
            Con::Scalar(ty) => format!("{ty:?}"),
            Con::Array(it, n) => format!("[{}; {n}]", self.show(*it, names)),
            Con::Simd(it, n) => format!("simd[{}; {n}]", self.show(*it, names)),
            Con::MaybeUninit(it) => format!("MaybeUninit<{}>", self.show(*it, names)),
            Con::Instance(id, all) | Con::Witness(id, all) => format!("{}<{}>", name(id), list(all)),
            Con::Const(n) => format!("{n}"),
        }
    }

    pub fn layout(&mut self, ct: Ct) -> Option<Rc<Layout>> {
        if let Some(found) = self.layouts.get(&ct) {
            return found.clone();
        }
        // A type that contains itself directly finds this and so has no layout.
        self.layouts.insert(ct, None);
        let found = self.find_layout(ct).filter(|it| it.size <= 1 << 31).map(Rc::new);
        self.layouts.insert(ct, found.clone());
        found
    }

    fn find_layout(&mut self, ct: Ct) -> Option<Layout> {
        match self.con(ct).clone() {
            Con::Scalar(ty) => {
                let int = |bits: u32| (bits as u64 / 8, NO_NICHE);
                let (size, niche) = match ty {
                    Ty::Unit => return Some(Layout::plain(0, 1, NO_NICHE)),
                    Ty::Bool => (1, Niche { bytes: range(0, 1), numbers: range(2, 254) }),
                    Ty::Usize | Ty::Isize | Ty::RawPointer => (8, NO_NICHE),
                    Ty::NonNull => (8, Niche { bytes: range(0, 8), numbers: range(0, 1) }),
                    Ty::Int(it) => int(int_width(it)),
                    Ty::Float(Format::Binary32) | Ty::MaybeNan(Format::Binary32) => (4, NO_NICHE),
                    Ty::Float(Format::Binary64) | Ty::MaybeNan(Format::Binary64) => (8, NO_NICHE),
                    Ty::Term(_) => unreachable!(),
                };
                Some(Layout::plain(size, size, niche))
            }
            Con::MaybeUninit(inner) => {
                let inner = self.layout(inner)?;
                Some(Layout::plain(inner.size, inner.align, NO_NICHE))
            }
            Con::Array(element, count) => {
                let inner = self.layout(element)?;
                let niche = if count == 0 { NO_NICHE } else { inner.niche };
                let mut layout = Layout::plain(inner.size.checked_mul(count)?, inner.align, niche);
                layout.inhabited = count == 0 || inner.inhabited;
                Some(layout)
            }
            Con::Simd(lane, count) => {
                let inner = self.layout(lane)?;
                let size = inner.size * count;
                Some(Layout::plain(size, size, inner.niche))
            }
            Con::Instance(id, arguments) => {
                let definition =
                    self.definitions.get(&id).unwrap_or_else(|| panic!("no type {id:x}")).clone();
                let env = self.environment(&definition.generics.terms, &arguments);
                let mut variants = Vec::new();
                for fields in &definition.variants {
                    let mut own = Vec::new();
                    for ty in fields {
                        let ct = self.resolve(&env, *ty)?;
                        own.push((ct, self.layout(ct)?.extent()));
                    }
                    variants.push(own);
                }
                let mut layout = arrange(&definition.repr, &variants);
                if let Some((first, last)) = definition.repr.valid {
                    let count = 1u128 << (8 * layout.size);
                    let past = (last as u128 + 1).min(count);
                    layout.niche = Niche {
                        bytes: range(0, layout.size as u128),
                        numbers: range(past % count, count - (past - first as u128)),
                    };
                }
                if definition.hides_niche {
                    layout.niche = NO_NICHE;
                }
                Some(layout)
            }
            Con::Const(_) | Con::Witness(..) => None,
        }
    }

    pub fn size(&mut self, ct: Ct) -> u64 {
        self.layout(ct).map_or(0, |it| it.size)
    }
}

pub enum ConstantAt {
    Static(Id),
    Number(u64),
}

// ---- Arranging fields and tags

struct Case {
    index: usize,
    discriminant: i64,
    order: Vec<u32>,
    extents: Vec<Extent>,
    size: u64,
    align: u64,
    niche: Niche,
}

impl Case {
    fn has_no_values(&self) -> bool {
        self.extents.iter().any(|it| !it.inhabited)
    }
    fn is_present(&self) -> bool {
        !(self.has_no_values() && self.extents.iter().all(takes_no_room))
    }
}

fn takes_no_room(it: &Extent) -> bool {
    it.size == 0 && it.align == 1
}

fn round_up(n: u64, align: u64) -> u64 {
    n.div_ceil(align) * align
}

fn place(order: &[u32], start: u64, extents: &[Extent]) -> Vec<u64> {
    let mut offsets = vec![0; extents.len()];
    let mut at = start;
    let mut put = |i: usize| {
        offsets[i] = round_up(at, extents[i].align);
        at = offsets[i] + extents[i].size;
    };
    if order.is_empty() {
        (0..extents.len()).for_each(&mut put);
    } else {
        order.iter().for_each(|i| put(*i as usize));
    }
    offsets
}

fn end(offsets: &[u64], extents: &[Extent]) -> u64 {
    offsets.iter().zip(extents).map(|(at, it)| at + it.size).max().unwrap_or(0)
}

/// The last with the highest score.
fn last_best<T>(all: impl Iterator<Item = T>, score: impl Fn(&T) -> u128) -> Option<T> {
    all.max_by_key(|it| score(it))
}

fn best_niche(size: u64, niches: &[Niche]) -> Niche {
    let most = niches.iter().map(|it| it.numbers.size).max().unwrap_or(0).max(1);
    let equals = || niches.iter().filter(|it| it.numbers.size >= most);
    let size = size as u128;
    // The first in memory, and the last.
    let Some(first) = last_best(equals(), |it| size.saturating_sub(it.bytes.start)) else {
        return NO_NICHE;
    };
    let last = last_best(equals(), |it| it.bytes.start).unwrap();
    if first.bytes.start > 0 && size.saturating_sub(first.bytes.end()) < last.bytes.start { *last } else { *first }
}

struct Plan {
    size: u64,
    align: u64,
    starts: Vec<u64>,
    tag: Range,
    tags: Vec<Option<u64>>,
    untagged: Option<u32>,
    niche: Niche,
}

fn power(bytes: u128) -> u128 {
    1u128 << (8 * bytes)
}

fn longest_gap(count: u128, used: &[u128]) -> Range {
    let steps = |from: u128, to: u128| (to + count - from - 1) % count;
    let greatest = used.iter().copied().max().unwrap_or(0);
    let mut best: Option<(u128, u128, u128)> = None;
    let mut sorted = used.to_vec();
    sorted.sort();
    for n in used {
        // The next one after it, cyclically, is the closest.
        let next = sorted[sorted.partition_point(|it| it <= n) % sorted.len()];
        let free = steps(*n, next).min(count);
        let score = free * count + steps(*n, greatest);
        if best.is_none_or(|it| score >= it.0) {
            best = Some((score, *n, free));
        }
    }
    match best {
        Some((_, n, free)) => range((n + 1) % count, free),
        None => range(1, count - 1),
    }
}

fn takes_the_end(gap: Niche, wanted: u128) -> bool {
    let count = power(gap.bytes.size);
    let first_valid = gap.numbers.end() % count;
    let last_valid = (gap.numbers.start + count - 1) % count;
    let from_zero = |n: u128| (n % count).min(count - n % count);
    if wanted == 1 && !(first_valid == 0 && last_valid == 1) {
        from_zero(gap.numbers.end() - 1) <= from_zero(gap.numbers.start)
    } else {
        first_valid <= last_valid
            && if first_valid + last_valid < count {
                wanted <= first_valid
            } else {
                count < last_valid + wanted
            }
    }
}

fn arrange(repr: &Repr, variants: &[Vec<(Ct, Extent)>]) -> Layout {
    let cases: Vec<Case> = variants
        .iter()
        .enumerate()
        .map(|(index, fields)| {
            let extents: Vec<Extent> = fields.iter().map(|it| it.1).collect();
            let order = repr.orders.get(index).cloned().unwrap_or_default();
            let offsets = place(&order, 0, &extents);
            let align = extents.iter().map(|it| it.align).max().unwrap_or(1).max(repr.align).max(1);
            let size = round_up(end(&offsets, &extents), align);
            let niches: Vec<Niche> = offsets
                .iter()
                .zip(&extents)
                .map(|(at, it)| Niche {
                    bytes: range(*at as u128 + it.niche.bytes.start, it.niche.bytes.size),
                    numbers: it.niche.numbers,
                })
                .collect();
            Case {
                index,
                discriminant: repr.discriminants.get(index).copied().unwrap_or(index as i64),
                order,
                size,
                align,
                niche: best_niche(size, &niches),
                extents,
            }
        })
        .collect();
    let plan = match repr.tag {
        Some(ty) => tag_in_front(&cases, int_width(ty) as u64 / 8),
        None => best_plan(&cases),
    };
    let variants = cases
        .iter()
        .map(|case| {
            place(&case.order, plan.starts[case.index], &case.extents)
                .into_iter()
                .zip(variants[case.index].iter().map(|it| it.0))
                .collect()
        })
        .collect();
    Layout {
        size: plan.size,
        align: plan.align,
        inhabited: !cases.iter().all(Case::has_no_values),
        niche: plan.niche,
        variants,
        tag_offset: plan.tag.start as u64,
        tag_size: plan.tag.size as u64,
        tags: plan.tags,
        untagged: plan.untagged,
    }
}

fn common_align(cases: &[Case]) -> u64 {
    cases.iter().map(|it| it.align).max().unwrap_or(1).max(1)
}

fn no_tag(cases: &[Case]) -> Plan {
    let only = cases.iter().find(|it| it.is_present());
    let align = common_align(cases);
    Plan {
        size: round_up(cases.iter().map(|it| it.size).max().unwrap_or(0), align),
        align,
        starts: vec![0; cases.len()],
        tag: range(0, 0),
        tags: vec![None; cases.len()],
        untagged: only.map(|it| it.index as u32),
        niche: only.map_or(NO_NICHE, |it| it.niche),
    }
}

fn fits_in(size: u64, numbers: &[i64]) -> bool {
    let below = numbers.iter().map(|n| if *n < 0 { n.unsigned_abs() as u128 } else { 0 }).max().unwrap_or(0);
    let above = numbers.iter().map(|n| (*n).max(0) as u128).max().unwrap_or(0);
    let limit = if below == 0 { power(size as u128) } else { power(size as u128) / 2 };
    below <= limit && above < limit
}

fn tag_size(cases: &[Case]) -> u64 {
    let numbers: Vec<i64> = cases.iter().filter(|it| !it.has_no_values()).map(|it| it.discriminant).collect();
    let in_memory = |case: &Case| -> Vec<Extent> {
        if case.order.is_empty() {
            case.extents.clone()
        } else {
            case.order.iter().map(|i| case.extents[*i as usize]).collect()
        }
    };
    let room = cases
        .iter()
        .map(|case| in_memory(case).iter().find(|it| !takes_no_room(it)).map_or(32, |it| it.align))
        .min()
        .unwrap_or(32)
        .min(32);
    let narrowest = [1, 2, 4].into_iter().find(|size| fits_in(*size, &numbers)).unwrap_or(8);
    if room <= 16 { narrowest.max(room.min(8)) } else { narrowest }
}

fn tag_in_front(cases: &[Case], size: u64) -> Plan {
    let align = common_align(cases).max(size);
    let number = |n: i64| n as i128 as u128 & (power(size as u128) - 1);
    let last_byte =
        cases.iter().map(|it| end(&place(&it.order, size, &it.extents), &it.extents)).max().unwrap_or(0);
    let used: Vec<u128> = cases.iter().filter(|it| !it.has_no_values()).map(|it| number(it.discriminant)).collect();
    Plan {
        size: round_up(size.max(last_byte), align),
        align,
        starts: vec![size; cases.len()],
        tag: range(0, size as u128),
        tags: cases.iter().map(|it| (!it.has_no_values()).then(|| number(it.discriminant) as u64)).collect(),
        untagged: None,
        niche: Niche { bytes: range(0, size as u128), numbers: longest_gap(power(size as u128), &used) },
    }
}

fn tag_in_niche(cases: &[Case]) -> Option<Plan> {
    let host = last_best(cases.iter(), |it| it.size as u128)?;
    let gap = host.niche;
    let guests: Vec<usize> =
        cases.iter().filter(|it| it.is_present() && it.index != host.index).map(|it| it.index).collect();
    let lowest = guests.iter().copied().min().unwrap_or(cases.len());
    let count = (guests.iter().copied().max().unwrap_or(0) + 1).saturating_sub(lowest) as u128;
    if count > gap.numbers.size {
        return None;
    }
    let left = gap.numbers.size - count;
    let at_end = gap.bytes.size > 0 && takes_the_end(gap, count);
    let first_tag = gap.numbers.start + if at_end { left } else { 0 };
    let align = common_align(cases);
    let size = round_up(host.size, align);
    let start = |case: &Case| {
        if case.index == host.index || case.size as u128 <= gap.bytes.start {
            0
        } else {
            round_up(gap.bytes.end() as u64, case.align)
        }
    };
    if cases.iter().any(|it| start(it) + it.size > size) {
        return None;
    }
    let tag_of = |case: &Case| {
        let i = case.index;
        (i >= lowest && ((i - lowest) as u128) < count && i != host.index)
            .then(|| ((first_tag + (i - lowest) as u128) % power(gap.bytes.size)) as u64)
    };
    Some(Plan {
        size,
        align,
        starts: cases.iter().map(start).collect(),
        tag: gap.bytes,
        tags: cases.iter().map(tag_of).collect(),
        untagged: Some(host.index as u32),
        niche: Niche {
            bytes: gap.bytes,
            numbers: range(gap.numbers.start + if at_end { 0 } else { count }, left),
        },
    })
}

fn best_plan(cases: &[Case]) -> Plan {
    if cases.iter().filter(|it| it.is_present()).count() <= 1 {
        return no_tag(cases);
    }
    let plain = tag_in_front(cases, tag_size(cases));
    match tag_in_niche(cases) {
        Some(other)
            if other.size < plain.size
                || other.size == plain.size && plain.niche.numbers.size < other.niche.numbers.size =>
        {
            other
        }
        _ => plain,
    }
}

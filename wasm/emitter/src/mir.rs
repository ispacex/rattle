// SPDX-License-Identifier: Apache-2.0
// Added in the ispacex/rattle fork; not part of the upstream release.

//! Reads the MIR that `rattle mir` writes. The formats are those of compiler/mir and compiler/encoding.

#![allow(dead_code)]

pub type Id = u64;
pub type Local = u32;

pub struct Reader<'a> {
    pub bytes: &'a [u8],
    pub at: usize,
}

pub trait Pack: Sized {
    fn read(r: &mut Reader) -> Self;
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Reader { bytes, at: 0 }
    }
    pub fn take(&mut self, n: usize) -> &'a [u8] {
        let found = &self.bytes[self.at..self.at + n];
        self.at += n;
        found
    }
    pub fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }
    pub fn raw_u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    pub fn raw_u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    /// A length or number that is one byte if it is small.
    pub fn compact(&mut self) -> u32 {
        match self.u8() {
            255 => self.raw_u32(),
            n => n as u32,
        }
    }
    fn tag(&mut self, names: &str) -> u8 {
        let tag = self.u8();
        let count = names.split(',').count();
        assert!((tag as usize) < count, "bad tag {tag} for one of {names}");
        tag
    }
}

impl Pack for u32 {
    fn read(r: &mut Reader) -> Self {
        r.compact()
    }
}
impl Pack for u64 {
    fn read(r: &mut Reader) -> Self {
        r.raw_u64()
    }
}
impl Pack for i64 {
    fn read(r: &mut Reader) -> Self {
        let negative = bool::read(r);
        let distance = r.raw_u64();
        if negative { (-1i64).wrapping_sub(distance as i64) } else { distance as i64 }
    }
}
impl Pack for bool {
    fn read(r: &mut Reader) -> Self {
        r.tag("false,true") == 1
    }
}
impl Pack for u128 {
    fn read(r: &mut Reader) -> Self {
        match r.tag("small,word,wide") {
            0 => u32::read(r) as u128,
            1 => r.raw_u64() as u128,
            _ => r.raw_u64() as u128 | (r.raw_u64() as u128) << 64,
        }
    }
}
impl<T: Pack> Pack for Option<T> {
    fn read(r: &mut Reader) -> Self {
        (r.tag("none,some") == 1).then(|| T::read(r))
    }
}
impl<A: Pack, B: Pack> Pack for (A, B) {
    fn read(r: &mut Reader) -> Self {
        let a = A::read(r);
        (a, B::read(r))
    }
}
impl<T: Pack> Pack for Box<T> {
    fn read(r: &mut Reader) -> Self {
        Box::new(T::read(r))
    }
}

/// The count and bytes of a list. A count of none with bytes is a string of constants.
fn list<'a>(r: &mut Reader<'a>) -> (usize, &'a [u8]) {
    let first = r.compact();
    if first == 0 {
        return (0, &[]);
    }
    let size = r.raw_u32() as usize;
    (first as usize - 1, r.take(size))
}

impl<T: Pack> Pack for Vec<T> {
    fn read(r: &mut Reader) -> Self {
        let (count, bytes) = list(r);
        let mut inner = Reader::new(bytes);
        let all = (0..count).map(|_| T::read(&mut inner)).collect();
        assert_eq!(inner.at, bytes.len(), "a list has bytes left over");
        all
    }
}

macro_rules! plain_enum { ($($(#[$m:meta])* $name:ident { $($case:ident)* })*) => { $(
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub enum $name { $($case),* }
    impl Pack for $name {
        fn read(r: &mut Reader) -> Self {
            let all = [$($name::$case),*];
            let tag = r.u8() as usize;
            assert!(tag < all.len(), concat!("bad tag {} for ", stringify!($name)), tag);
            all[tag]
        }
    }
)* } }

macro_rules! packed_enum { ($(#[$m:meta])* $name:ident { $($case:ident $(($($field:ty),*))? ,)* }) => {
    $(#[$m])*
    pub enum $name { $($case $(($($field),*))?),* }
    impl Pack for $name {
        #[allow(unused_assignments)]
        fn read(r: &mut Reader) -> Self {
            let tag = r.u8();
            let mut own = 0u8;
            $(
                if tag == own { return $name::$case $(($(<$field>::read(r)),*))?; }
                own += 1;
            )*
            panic!(concat!("bad tag {} for ", stringify!($name)), tag)
        }
    }
} }

macro_rules! packed_struct { ($($name:ident { $($field:ident: $ty:ty,)* })*) => { $(
    #[derive(Debug, Clone)]
    pub struct $name { $(pub $field: $ty),* }
    impl Pack for $name {
        fn read(r: &mut Reader) -> Self {
            $(let $field = <$ty>::read(r);)*
            $name { $($field),* }
        }
    }
)* } }

plain_enum! {
    AbortKind { UserAbort StackOverflow HeapOverflow TypeOverflow TableOverflow }
    IntTy { U8 U16 U32 U64 U128 I8 I16 I32 I64 I128 }
    Format { Binary32 Binary64 }
    Mode { Strict Wrapping Saturating AnyNan }
    Rounding { TowardZero TowardNegative TowardPositive TiesAway TiesEven }
    WideOp { OverflowingAdd OverflowingSub OverflowingMul WideningMul WideningCarrylessMul }
    BulkOp { CopyBytes CopyNonoverlapping FillBytes CompareBytes }
    Ordering { AcquireRelease SeqCst }
}

packed_enum! { #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] Ty {
    Unit, Bool, Usize, Isize, RawPointer, NonNull, Int(IntTy), Float(Format), MaybeNan(Format), Term(u32),
} }
packed_enum! { #[derive(Clone, Debug)] Term {
    Type(Ty), FixedArray(Ty, u64), FixedSimd(Ty, u32), MaybeUninit(Ty), Named(Id, Vec<u32>), Const(u64),
    Array(u32, u32), Simd(u32, u32), Impl(Id, Vec<u32>), Part(u32, u32), Apply(u32, Vec<u32>),
} }
packed_enum! { #[derive(Clone, Copy, Debug, PartialEq, Eq)] Operand {
    Copy(Local), Constant(Ty, u64), WideConstant(Ty, u128),
} }
packed_enum! { #[derive(Clone, Copy, Debug)] Projection {
    Field(u32, u32), Element(Operand), Further(Operand), Unaligned,
} }
packed_enum! { #[derive(Clone, Copy, Debug)] GenericArg {
    Known(u32), FromTable(Operand), TablePart(Operand, u32),
} }
packed_enum! { #[derive(Clone, Debug)] FunctionRef {
    Function(Id, Vec<GenericArg>), Method(GenericArg, Id, u32, Vec<GenericArg>), Indirect(Operand),
    IndirectC(Operand),
} }
packed_enum! { #[derive(Clone, Copy, Debug, PartialEq, Eq)] UnaryOp {
    Neg, Not, Abs(Mode), LeadingZeros, TrailingZeros, CountOnes, SwapBytes, ReverseBits, IsNan, Canonical,
    Sqrt(Mode), ToWhole(Mode, Rounding),
} }
packed_enum! { #[derive(Clone, Copy, Debug, PartialEq, Eq)] BinaryOp {
    Add(Mode), Sub(Mode), Mul(Mode), Div(Mode), Rem(Mode), Min(Mode), Max(Mode), Minimum(Mode), Maximum(Mode),
    CopySign, BitAnd, BitOr, BitXor, BitNand, Shl(Mode), Shr(Mode), RotateLeft, RotateRight, BitDeposit,
    BitExtract, CarrylessMul, Eq, Ne, Lt, Le, Gt, Ge, ThreeWay,
} }
packed_enum! { #[derive(Clone, Debug)] Intrinsic {
    Wide(WideOp, Ty), FunnelShl, FunnelShr, Select(Ty), Repeat(Ty), BlackBox(Ty), Transmute(Ty, Ty), Prefetch,
    SpinLoop, Offset, Distance, Addr, WithAddr, ExposeProvenance, WithExposedProvenance, MapPages, UnmapPages,
    AtomicLoad(Ordering, Ty), AtomicStore(Ordering, Ty), Swap(Ordering, Ty), CompareExchange(Ordering, Ty),
    Fetch(BinaryOp, Ordering, Ty), Fence, Spawn, Wait, Wake, SystemCall(CallName), RemapPages,
} }
packed_enum! { #[derive(Clone, Debug)] Rvalue {
    Operand(Operand), Unary(UnaryOp, Ty, Operand), Binary(BinaryOp, Ty, Operand, Operand),
    MulAdd(Mode, Ty, Operand, Operand, Operand), Cast(Ty, Ty, Operand), TruncatingCast(Ty, Ty, Operand),
    SaturatingCast(Ty, Ty, Operand), BitCast(Ty, Ty, Operand), RoundingCast(Mode, Ty, Ty, Operand),
    ChooseBits(Format, Operand), Construct(Ty, u32, Vec<Operand>), Extract(Operand, u32, u32),
    VariantOf(Operand), Load(Place), AddressOf(Place), VariantAt(Place), SizeOf(Ty), AlignOf(Ty),
    SizeFrom(GenericArg), AlignFrom(GenericArg), ConstValue(u32), IsSame(GenericArg, GenericArg),
    FunctionPointer(FunctionRef), CFunctionPointer(Id), TablePointer(u32), StaticPointer(Id),
    ThreadLocalPointer(Id), Intrinsic(Intrinsic, Vec<Operand>),
} }
packed_enum! { #[derive(Clone, Copy, Debug)] Mask {
    TrueLanes(Operand), TopBits(Operand), SetBits(Operand), FirstLanes(Operand),
} }
packed_enum! { #[derive(Clone, Debug)] VectorOp {
    EachLane(Rvalue), AllOnesIf(Rvalue), LaneIndices, Select(Mask, Operand, Operand),
    Fold(BinaryOp, Operand, Operand), GetLane(Operand, Operand), SetLane(Operand, Operand, Operand),
    Shuffle(Operand, Operand, Vec<u32>), ShuffleBy(Operand, Operand, Operand),
    Swizzle(Option<u32>, Operand, Operand), ToBools(Mask), ToBitmask(Operand), FromArray(Operand),
    ToArray(Operand), Reinterpret(Operand), MaskedLoad(Mask, Operand, Operand), Gather(Mask, Operand, Operand),
    MaskedStore(Mask, Operand, Operand), Scatter(Mask, Operand, Operand), Sha256Rounds(Operand, Operand),
    Sha256Schedule(Operand),
} }
packed_enum! { #[derive(Clone, Debug)] Statement {
    Assign(Local, Rvalue), Store(Place, Operand), Vector(Local, VectorOp), Bulk(Local, BulkOp, Vec<Operand>),
    Call(Local, FunctionRef, Vec<Operand>), ReadConstant(Local, GenericArg, Id, u32),
    WithStorage(Local, Ty, Body), WithWitness(Operand, Id, Vec<Term>, Vec<Ty>, Body),
    Cond(Operand, Body, Body), Switch(Operand, Vec<Arm>, Body), Block(Body), Loop(Body), Exit(u32),
    Return(Operand), Label(u32), Abort(AbortKind), Unreachable,
} }
packed_enum! { #[derive(Clone, Debug)] Constant {
    Scalar(Ty, u128), Aggregate(Ty, u32, Constants), Function(Id, Vec<u32>), Table(u32), Static(Id, u64),
    Repeat(Ty, u64, Repeated),
} }
packed_enum! { #[derive(Clone, Debug)] Entry { Start, Resume(Place, Local, u32), } }
packed_enum! { #[derive(Clone, Copy, Debug)] ImplConstant {
    InStatic(Id), Forwarded(u32, Id, u32), ConstParameter(u32),
} }
packed_enum! { #[derive(Clone, Debug)] Declaration {
    Type(TypeDefinition), Impl(Impl), ThreadLocal(ThreadLocal), Static(Static),
} }

pub type Body = Vec<Statement>;

packed_struct! {
    Place { pointer: Operand, ty: Ty, projections: Vec<Projection>, }
    Arm { keys: Vec<u128>, body: Body, }
    Generics { parameter_count: u32, terms: Vec<Term>, }
    Function {
        generics: Generics, parameters: Vec<Ty>, result: Ty, variables: Vec<Ty>, entry: Entry, body: Body,
    }
    Repr {
        orders: Vec<Vec<u32>>, discriminants: Vec<i64>, tag: Option<IntTy>, align: u64,
        valid: Option<(u64, u64)>,
    }
    TypeDefinition { generics: Generics, variants: Vec<Vec<Ty>>, repr: Repr, hides_niche: bool, }
    Method { function: Id, arguments: Vec<u32>, }
    Impl {
        trait_id: Id, generics: Generics, parts: Vec<u32>, constants: Vec<ImplConstant>, methods: Vec<Method>,
    }
    ThreadLocal { terms: Vec<Term>, ty: Ty, }
    Static { id: Id, terms: Vec<Term>, ty: Ty, initial: Constant, writable: bool, }
}

#[derive(Clone, Debug)]
pub struct CallName(pub String);

impl Pack for CallName {
    fn read(r: &mut Reader) -> Self {
        let size = r.raw_u32() as usize;
        CallName(String::from_utf8(r.take(size).to_vec()).unwrap())
    }
}

#[derive(Clone, Debug)]
pub enum Constants {
    Listed(Vec<Constant>),
    Bytes(Vec<u8>),
}

impl Pack for Constants {
    fn read(r: &mut Reader) -> Self {
        let (count, bytes) = list(r);
        if count == 0 {
            return Constants::Bytes(bytes.to_vec());
        }
        let mut inner = Reader::new(bytes);
        let all = (0..count).map(|_| Constant::read(&mut inner)).collect();
        assert_eq!(inner.at, bytes.len(), "constants have bytes left over");
        Constants::Listed(all)
    }
}

#[derive(Clone, Debug)]
pub struct Repeated(pub Box<Constant>);

impl Pack for Repeated {
    fn read(r: &mut Reader) -> Self {
        match Constants::read(r) {
            Constants::Bytes(bytes) => {
                assert_eq!(bytes.len(), 1);
                Repeated(Box::new(Constant::Scalar(Ty::Int(IntTy::U8), bytes[0] as u128)))
            }
            Constants::Listed(mut all) => {
                assert_eq!(all.len(), 1);
                Repeated(Box::new(all.pop().unwrap()))
            }
        }
    }
}

/// A whole packed item.
pub fn unpack<T: Pack>(bytes: &[u8]) -> T {
    let mut r = Reader::new(bytes);
    let it = T::read(&mut r);
    assert_eq!(r.at, bytes.len(), "an item has bytes left over");
    it
}

/// One crate's MIR, with its items still packed.
pub struct Crate {
    pub max_type_depth: u32,
    pub functions: Vec<(Id, String, Vec<u8>)>,
    pub declarations: Vec<(Id, String, Vec<u8>)>,
}

pub fn read_crate(file: &[u8]) -> Result<Crate, String> {
    let rest = file.strip_prefix(b"rattle ").ok_or("not a file of the compiler")?;
    let end = rest.iter().position(|b| *b == b'\n').ok_or("no header")?;
    if !rest[..end].ends_with(b" mir") {
        return Err(format!("not MIR but `{}`", String::from_utf8_lossy(&rest[..end])));
    }
    let mut r = Reader::new(&rest[end + 1..]);
    let versions = r.raw_u64() as usize;
    r.take(versions);
    let max_type_depth = r.raw_u32();
    r.take(8); // the limits' checksum
    fn named(r: &mut Reader) -> Vec<(Id, String, Vec<u8>)> {
        let count = r.compact();
        (0..count)
            .map(|_| {
                let id = r.raw_u64();
                let size = r.compact() as usize;
                let name = String::from_utf8_lossy(r.take(size)).into_owned();
                let size = r.raw_u32() as usize;
                (id, name, r.take(size).to_vec())
            })
            .collect()
    }
    let functions = named(&mut r);
    let declarations = named(&mut r);
    Ok(Crate { max_type_depth, functions, declarations })
}

/// The id of an item, as compiler/base computes it from the path's names.
pub fn item_id(path: &[&str]) -> Id {
    path.iter().fold(0xcbf2_9ce4_8422_2325, |id, name| {
        name.bytes().chain([0xff]).fold(id, |hash: u64, byte| {
            (hash ^ byte as u64).wrapping_mul(0x100_0000_01b3)
        })
    })
}

// SPDX-License-Identifier: Apache-2.0
// Added in the ispacex/rattle fork; not part of the upstream release.

//! The routines that every module has: arithmetic on 128 bits, bit tricks that WebAssembly has no
//! instruction for, comparing bytes, and handing out pages. See `wasm::assemble` for the notation.

use crate::wasm::{Func, Module, V, assemble};
use std::collections::HashMap;

use V::{I32, I64};

/// Globals, by number.
pub const SP: u32 = 0;
pub const STACK_LIMIT: u32 = 1;
/// The first free run of pages, by address, and the end of what was ever handed out.
const FREE: u32 = 2;
pub const TOP: u32 = 3;

/// Imports, by number.
pub const ABORT: u32 = 0;
pub const SYSTEM_CALL: u32 = 1;
pub const FMOD: u32 = 2;
pub const IMPORTS: u32 = 3;

type Named = &'static [(&'static str, V)];

const ROUTINES: &[(&str, Named, Named, &[V], &str)] = &[
    // The 128 bits of a product.
    ("mul_wide_u", &[("a", I64), ("b", I64)], &[("t", I64), ("u", I64)], &[I64, I64], "
        =a 32 i64.shr_u =b 4294967295 i64.and i64.mul
        =a 4294967295 i64.and =b 4294967295 i64.and i64.mul 32 i64.shr_u i64.add .t
        =a 4294967295 i64.and =b 32 i64.shr_u i64.mul =t 4294967295 i64.and i64.add .u
        =a =b i64.mul
        =a 32 i64.shr_u =b 32 i64.shr_u i64.mul =t 32 i64.shr_u i64.add =u 32 i64.shr_u i64.add"),
    ("mul_wide_s", &[("a", I64), ("b", I64)], &[], &[I64, I64], "
        =a =b call mul_wide_u
        =a 63 i64.shr_s =b i64.and i64.sub =b 63 i64.shr_s =a i64.and i64.sub"),
    ("mul_128", &[("a", I64), ("ah", I64), ("b", I64), ("bh", I64)], &[], &[I64, I64], "
        =a =b call mul_wide_u =a =bh i64.mul i64.add =ah =b i64.mul i64.add"),
    ("mul_over_u128", &[("a", I64), ("ah", I64), ("b", I64), ("bh", I64)],
        &[("o", I32), ("lo", I64), ("hi", I64), ("x", I64), ("y", I64)], &[I64, I64, I32], "
        =ah i64.eqz =bh i64.eqz i32.or i32.eqz .o
        =a =b call mul_wide_u .hi .lo
        =ah =b call mul_wide_u i64.eqz i32.eqz =o i32.or .o .x
        =a =bh call mul_wide_u i64.eqz i32.eqz =o i32.or .o .y
        =hi =x i64.add :hi =x i64.lt_u =o i32.or .o
        =hi =y i64.add :hi =y i64.lt_u =o i32.or .o
        =lo =hi =o"),
    ("mul_over_s128", &[("a", I64), ("ah", I64), ("b", I64), ("bh", I64)],
        &[("o", I32), ("n", I64)], &[I64, I64, I32], "
        =ah =bh i64.xor 63 i64.shr_s .n
        =a =ah =ah 63 i64.shr_s call negate_if .ah .a
        =b =bh =bh 63 i64.shr_s call negate_if .bh .b
        =a =ah =b =bh call mul_over_u128 .o .ah .a
        =o
        =ah 0 i64.lt_s
        =n i64.eqz i32.eqz =a i64.eqz i32.and =ah -9223372036854775808 i64.eq i32.and i32.eqz i32.and
        i32.or .o
        =a =ah =n call negate_if =o"),
    // Negates if the mask is all ones, and not if it is zero.
    ("negate_if", &[("a", I64), ("ah", I64), ("n", I64)], &[], &[I64, I64], "
        =a =n i64.xor =n i64.sub
        =ah =n i64.xor =a i64.eqz i64.extend_i32_u =n i64.and i64.add"),
    ("div_rem_u128", &[("a", I64), ("ah", I64), ("b", I64), ("bh", I64)],
        &[("r", I64), ("rh", I64), ("i", I32), ("top", I32)], &[I64, I64, I64, I64], "
        =ah =bh i64.or i64.eqz if
            =a =b i64.div_u 0 =a =b i64.rem_u 0 return
        end
        =b =bh i64.or i64.eqz if unreachable end
        #128 .i
        =ah i64.eqz if =a .ah 0 .a #64 .i end
        loop
            =rh 0 i64.lt_s .top
            =rh 1 i64.shl =r 63 i64.shr_u i64.or .rh
            =r 1 i64.shl =ah 63 i64.shr_u i64.or .r
            =ah 1 i64.shl =a 63 i64.shr_u i64.or .ah
            =a 1 i64.shl .a
            =top =rh =bh i64.gt_u i32.or =rh =bh i64.eq =r =b i64.ge_u i32.and i32.or if
                =rh =bh i64.sub =r =b i64.lt_u i64.extend_i32_u i64.sub .rh
                =r =b i64.sub .r
                =a 1 i64.or .a
            end
            =i #1 i32.sub :i br_if 0
        end
        =a =ah =r =rh"),
    ("div_rem_s128", &[("a", I64), ("ah", I64), ("b", I64), ("bh", I64)],
        &[("n", I64), ("m", I64), ("r", I64), ("rh", I64)], &[I64, I64, I64, I64], "
        =ah 63 i64.shr_s .m =bh 63 i64.shr_s =m i64.xor .n
        =a =ah =m call negate_if .ah .a
        =b =bh =bh 63 i64.shr_s call negate_if .bh .b
        =a =ah =b =bh call div_rem_u128 .rh .r .ah .a
        =a =ah =n call negate_if =r =rh =m call negate_if"),
    ("shl_128", &[("a", I64), ("ah", I64), ("n", I64)], &[], &[I64, I64], "
        =n 127 i64.and .n
        =n i64.eqz if =a =ah return end
        =n 64 i64.ge_u if 0 =a =n i64.shl return end
        =a =n i64.shl =ah =n i64.shl =a 64 =n i64.sub i64.shr_u i64.or"),
    ("shr_u128", &[("a", I64), ("ah", I64), ("n", I64)], &[], &[I64, I64], "
        =n 127 i64.and .n
        =n i64.eqz if =a =ah return end
        =n 64 i64.ge_u if =ah =n i64.shr_u 0 return end
        =a =n i64.shr_u =ah 64 =n i64.sub i64.shl i64.or =ah =n i64.shr_u"),
    ("shr_s128", &[("a", I64), ("ah", I64), ("n", I64)], &[], &[I64, I64], "
        =n 127 i64.and .n
        =n i64.eqz if =a =ah return end
        =n 64 i64.ge_u if =ah =n i64.shr_s =ah 63 i64.shr_s return end
        =a =n i64.shr_u =ah 64 =n i64.sub i64.shl i64.or =ah =n i64.shr_s"),
    ("swap_bytes", &[("a", I64)], &[], &[I64], "
        =a 8 i64.shr_u 71777214294589695 i64.and =a 71777214294589695 i64.and 8 i64.shl i64.or .a
        =a 16 i64.shr_u 281470681808895 i64.and =a 281470681808895 i64.and 16 i64.shl i64.or .a
        =a 32 i64.rotl"),
    ("reverse_bits", &[("a", I64)], &[], &[I64], "
        =a 1 i64.shr_u 6148914691236517205 i64.and =a 6148914691236517205 i64.and 1 i64.shl i64.or .a
        =a 2 i64.shr_u 3689348814741910323 i64.and =a 3689348814741910323 i64.and 2 i64.shl i64.or .a
        =a 4 i64.shr_u 1085102592571150095 i64.and =a 1085102592571150095 i64.and 4 i64.shl i64.or .a
        =a call swap_bytes"),
    // The bits of `a`, from the lowest, go to where `m` has ones; and the other way round.
    ("deposit", &[("a", I64), ("m", I64)], &[("r", I64)], &[I64], "
        block loop
            =m i64.eqz br_if 1
            =a 1 i64.and i64.eqz i32.eqz if =r =m 0 =m i64.sub i64.and i64.or .r end
            =a 1 i64.shr_u .a =m =m 1 i64.sub i64.and .m br 0
        end end =r"),
    ("extract", &[("a", I64), ("m", I64)], &[("r", I64), ("n", I64)], &[I64], "
        block loop
            =m i64.eqz br_if 1
            =a =m i64.ctz i64.shr_u 1 i64.and =n i64.shl =r i64.or .r
            =n 1 i64.add .n =m =m 1 i64.sub i64.and .m br 0
        end end =r"),
    ("carryless", &[("a", I64), ("b", I64)], &[("i", I64), ("lo", I64), ("hi", I64)], &[I64, I64], "
        block loop
            =b i64.eqz br_if 1
            =b i64.ctz .i =b =b 1 i64.sub i64.and .b
            =lo =a =i i64.shl i64.xor .lo
            =i i64.eqz i32.eqz if =hi =a 64 =i i64.sub i64.shr_u i64.xor .hi end br 0
        end end =lo =hi"),
    ("compare_bytes", &[("a", I32), ("b", I32), ("n", I32)], &[("x", I32), ("y", I32)], &[I32], "
        block loop
            =n #8 i32.lt_u br_if 1
            =a i64.load+0 =b i64.load+0 i64.ne br_if 1
            =a #8 i32.add .a =b #8 i32.add .b =n #8 i32.sub .n br 0
        end end
        block loop
            =n i32.eqz br_if 1
            =a i32.load8_u+0 :x =b i32.load8_u+0 :y i32.ne if #1 #-1 =x =y i32.gt_u select return end
            =a #1 i32.add .a =b #1 i32.add .b =n #1 i32.sub .n br 0
        end end #0"),
    // Free runs are listed by address. Each holds the next one's address and its own size.
    ("map_pages", &[("size", I64)], &[("n", I32), ("at", I32), ("before", I32), ("end", I64)], &[I64], "
        =size i64.eqz =size 4294901760 i64.gt_u i32.or if 0 return end
        =size 4095 i64.add -4096 i64.and :size i32.wrap_i64 .n
        $free .at
        block loop
            =at i32.eqz br_if 1
            =at i32.load+4 =n i32.ge_u if
                =at i32.load+4 =n i32.eq if
                    =before if =before =at i32.load+0 i32.store+0 else =at i32.load+0 !free end
                else
                    =at =at i32.load+4 =n i32.sub i32.store+4
                    =at =at i32.load+4 i32.add .at
                end
                =at #0 =n memory.fill
                =at i64.extend_i32_u return
            end
            =at .before =at i32.load+0 .at br 0
        end end
        $top i64.extend_i32_u =size i64.add .end
        =end memory.size i64.extend_i32_u 16 i64.shl i64.gt_u if
            =end 65535 i64.add 16 i64.shr_u i32.wrap_i64 memory.size i32.sub memory.grow #-1 i32.eq if 0 return end
        end
        $top .at =end i32.wrap_i64 !top
        =at i64.extend_i32_u"),
    ("unmap_pages", &[("p", I64), ("size", I64)],
        &[("n", I32), ("at", I32), ("before", I32), ("next", I32)], &[], "
        =size i64.eqz if return end
        =size 4095 i64.add -4096 i64.and i32.wrap_i64 .n
        =p i32.wrap_i64 .at
        $free .next
        block loop
            =next i32.eqz br_if 1 =next =at i32.gt_u br_if 1
            =next .before =next i32.load+0 .next br 0
        end end
        =next i32.eqz i32.eqz =at =n i32.add =next i32.eq i32.and if
            =n =next i32.load+4 i32.add .n =next i32.load+0 .next
        end
        =before if
            =before =before i32.load+4 i32.add =at i32.eq if
                =before =before i32.load+4 =n i32.add i32.store+4
                =before =next i32.store+0 return
            end
            =before =at i32.store+0
        else =at !free end
        =at =next i32.store+0 =at =n i32.store+4"),
    ("remap_pages", &[("p", I64), ("size", I64), ("new", I64)], &[("to", I64)], &[I64], "
        =new call map_pages :to i64.eqz if 0 return end
        =to i32.wrap_i64 =p i32.wrap_i64 =size =new =size =new i64.lt_u select i32.wrap_i64 memory.copy
        =p =size call unmap_pages =to"),
];

/// Adds the imports, the globals and the routines, and gives each routine's number.
pub fn add(module: &mut Module) -> HashMap<&'static str, u32> {
    let abort = module.ty((vec![I32], vec![]));
    let call = module.ty((vec![I32, I64, I64, I64, I64, I64, I64], vec![I64]));
    let fmod = module.ty((vec![V::F64, V::F64], vec![V::F64]));
    for (name, ty) in [("abort", abort), ("system_call", call), ("fmod", fmod)] {
        module.imports.push(("host".into(), name.into(), ty));
    }
    module.globals = vec![(I32, 0); 4];
    let globals = HashMap::from([("sp", SP), ("limit", STACK_LIMIT), ("free", FREE), ("top", TOP)]);
    let functions: HashMap<&str, u32> =
        ROUTINES.iter().enumerate().map(|(i, it)| (it.0, IMPORTS + i as u32)).collect();
    for (name, params, locals, results, text) in ROUTINES {
        let ty = module.ty((params.iter().map(|it| it.1).collect(), results.to_vec()));
        module.funcs.push(Some(Func {
            ty,
            locals: locals.iter().map(|it| it.1).collect(),
            code: assemble(params, locals, text, &globals, &functions),
            name: format!("rt.{name}"),
        }));
    }
    functions
}

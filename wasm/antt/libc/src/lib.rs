// SPDX-License-Identifier: Apache-2.0
// Added in the ispacex/rattle fork; not part of the upstream release.

//! What AnTT takes from `libc`, for WebAssembly, where there is one thread and there are no pages to protect.
//!
//! A mapping is memory from the allocator. It is all there from the start, though an engine only gets a page
//! from its system when the page is written. A mapping can't be put at a given address, which AnTT is ready for.

#![allow(non_camel_case_types, clippy::missing_safety_doc)]

use std::alloc::{Layout, alloc_zeroed, dealloc};
pub use std::ffi::{c_int, c_ulong, c_void};

pub type pid_t = i32;
pub type sighandler_t = usize;
pub type rlim_t = u64;

pub const PROT_NONE: c_int = 0;
pub const PROT_READ: c_int = 1;
pub const PROT_WRITE: c_int = 2;
pub const MAP_PRIVATE: c_int = 2;
pub const MAP_ANON: c_int = 0x20;
pub const MAP_ANONYMOUS: c_int = 0x20;
pub const MAP_NORESERVE: c_int = 0x4000;
pub const MAP_FAILED: *mut c_void = !0usize as *mut c_void;
pub const MADV_FREE: c_int = 8;
pub const _SC_PAGESIZE: c_int = 30;
pub const RLIMIT_DATA: c_int = 2;
pub const RLIMIT_AS: c_int = 9;
pub const RLIM_INFINITY: rlim_t = !0;
pub const ENOMEM: c_int = 48; // wasi's number, which `std::io::Error` knows
pub const EPERM: c_int = 63;
pub const SIGABRT: c_int = 6;
pub const SIG_DFL: sighandler_t = 0;
pub const SIG_ERR: sighandler_t = !0;
pub const STDERR_FILENO: c_int = 2;

const PAGE: usize = 1 << 16;

/// How much AnTT is told that it may map. It sizes its tables by this.
const ADDRESS_SPACE: rlim_t = 3 << 30;

#[repr(C)]
pub struct rlimit {
    pub rlim_cur: rlim_t,
    pub rlim_max: rlim_t,
}

pub unsafe fn getrlimit(_: c_int, limit: *mut rlimit) -> c_int {
    unsafe { *limit = rlimit { rlim_cur: ADDRESS_SPACE, rlim_max: ADDRESS_SPACE } };
    0
}

pub unsafe fn sysconf(_: c_int) -> isize {
    PAGE as isize
}

pub unsafe fn mmap(at: *mut c_void, size: usize, _: c_int, _: c_int, _: c_int, _: i64) -> *mut c_void {
    // More than a quarter of the memory would leave too little for the rest.
    if !at.is_null() || size == 0 || size > 1 << 29 {
        return MAP_FAILED;
    }
    let new = unsafe { alloc_zeroed(Layout::from_size_align(size, PAGE).unwrap()) };
    if new.is_null() { MAP_FAILED } else { new.cast() }
}

pub unsafe fn munmap(at: *mut c_void, size: usize) -> c_int {
    unsafe { dealloc(at.cast(), Layout::from_size_align(size, PAGE).unwrap()) };
    0
}

pub unsafe fn mprotect(_: *mut c_void, _: usize, _: c_int) -> c_int {
    0
}

/// AnTT only takes this for giving memory back, and clears what isn't given back.
pub unsafe fn madvise(_: *mut c_void, _: usize, _: c_int) -> c_int {
    -1
}

pub unsafe fn _exit(status: c_int) -> ! {
    std::process::exit(status)
}

pub unsafe fn signal(_: c_int, _: sighandler_t) -> sighandler_t {
    0
}

pub unsafe fn raise(_: c_int) -> c_int {
    std::process::abort()
}

pub unsafe fn write(_: c_int, _: *const c_void, _: usize) -> isize {
    -1
}

pub unsafe fn tcgetpgrp(_: c_int) -> pid_t {
    -1
}

pub unsafe fn getpgrp() -> pid_t {
    0
}

/// No other process can be seen.
pub unsafe fn kill(_: pid_t, _: c_int) -> c_int {
    -1
}

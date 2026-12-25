// SPDX-License-Identifier: Apache-2.0
// Added in the ispacex/rattle fork; not part of the upstream release.

// node run.mjs PROGRAM.wasm ARGUMENTS...: runs a program that rattle-wasm wrote.
// `load` is for hosts that call its functions themselves. It takes the calls of Linux that a program makes.

import fs from "node:fs";

const kinds = ["user abort", "stack overflow", "heap overflow", "type overflow", "table overflow"];
kinds[99] = "something that the emitter can't write yet";
export class Abort extends Error {}
export class Exit extends Error {
  constructor(status) { super(`exit ${status}`); this.status = status; }
}

const [ENOENT, EIO, EBADF, EEXIST, EINVAL, ENOSYS] = [2, 5, 9, 17, 22, 38];
const errors = { ENOENT, EIO, EBADF, EEXIST, EINVAL, EACCES: 13, ENOTDIR: 20, EISDIR: 21, ENOTEMPTY: 39 };

export function load(bytes, { argv = [], env = {} } = {}) {
  let it;
  const view = () => new DataView(it.memory.buffer);
  const slice = (at, size) => new Uint8Array(it.memory.buffer, Number(at), Number(size));
  const text = (at) => {
    const all = new Uint8Array(it.memory.buffer, Number(at));
    return Buffer.from(all.subarray(0, all.indexOf(0))).toString();
  };
  const offsets = new Map();
  const stat = (at, s) => {
    slice(at, 144).fill(0);
    const [v, o] = [view(), Number(at)];
    const time = (i, ms) => {
      v.setBigInt64(o + i, BigInt(Math.floor(ms / 1000)), true);
      v.setBigInt64(o + i + 8, BigInt(Math.floor((ms % 1000) * 1e6)), true);
    };
    v.setBigUint64(o, BigInt(s.dev), true);
    v.setBigUint64(o + 8, BigInt(s.ino), true);
    v.setBigUint64(o + 16, BigInt(s.nlink), true);
    v.setUint32(o + 24, s.mode, true);
    v.setBigInt64(o + 48, BigInt(s.size), true);
    v.setBigInt64(o + 56, 4096n, true);
    v.setBigInt64(o + 64, BigInt(Math.ceil(s.size / 512)), true);
    time(72, s.atimeMs); time(88, s.mtimeMs); time(104, s.ctimeMs);
    return 0;
  };
  const place = (dir, path) => {
    if (Number(BigInt.asIntN(32, dir)) !== -100 && !text(path).startsWith("/")) throw { code: "EINVAL" };
    return text(path);
  };
  const read = (fd, at, size, position) => fs.readSync(Number(fd), slice(at, size), 0, Number(size), position);
  const calls = {
    [-1]: (at, size) => { fs.writeSync(2, slice(at, size)); return 0; },
    0: (fd, at, size) => {
      const own = offsets.get(Number(fd));
      const count = read(fd, at, size, own ?? null);
      if (own !== undefined) offsets.set(Number(fd), own + count);
      return count;
    },
    1: (fd, at, size) => fs.writeSync(Number(fd), slice(at, size)),
    3: (fd) => { offsets.delete(Number(fd)); fs.closeSync(Number(fd)); return 0; },
    5: (fd, at) => stat(at, fs.fstatSync(Number(fd))),
    8: (fd, offset, from) => {
      const start = from === 0n ? 0 : from === 1n ? offsets.get(Number(fd)) ?? 0 : fs.fstatSync(Number(fd)).size;
      offsets.set(Number(fd), start + Number(offset));
      return start + Number(offset);
    },
    17: (fd, at, size, position) => read(fd, at, size, Number(position)),
    18: (fd, at, size, position) => fs.writeSync(Number(fd), slice(at, size), 0, Number(size), Number(position)),
    35: () => 0,
    39: () => process.pid,
    77: (fd, size) => { fs.ftruncateSync(Number(fd), Number(size)); return 0; },
    228: (clock, at) => {
      const now = clock === 0n ? BigInt(Date.now()) * 1000000n : process.hrtime.bigint();
      view().setBigInt64(Number(at), now / 1000000000n, true);
      view().setBigInt64(Number(at) + 8, now % 1000000000n, true);
      return 0;
    },
    231: (status) => { throw new Exit(Number(status & 255n)); },
    257: (dir, path, flags, mode) => {
      const wanted = Number(flags) & ~0o2000000; // without O_CLOEXEC
      const c = fs.constants;
      let own = [c.O_RDONLY, c.O_WRONLY, c.O_RDWR][wanted & 3];
      if (wanted & 0o100) own |= c.O_CREAT;
      if (wanted & 0o200) own |= c.O_EXCL;
      if (wanted & 0o1000) own |= c.O_TRUNC;
      if (wanted & 0o2000) own |= c.O_APPEND;
      return fs.openSync(place(dir, path), own, Number(mode) || 0o666);
    },
    258: (dir, path, mode) => { fs.mkdirSync(place(dir, path), { mode: Number(mode) }); return 0; },
    262: (dir, path, at) => stat(at, fs.statSync(place(dir, path))),
    263: (dir, path, flags) => {
      const own = place(dir, path);
      if (flags & 0x200n) fs.rmdirSync(own); else fs.unlinkSync(own);
      return 0;
    },
    316: (from, a, to, b) => { fs.renameSync(place(from, a), place(to, b)); return 0; },
    318: (at, size) => { globalThis.crypto.getRandomValues(slice(at, size)); return Number(size); },
  };
  const unknown = new Set();
  const host = {
    abort: (kind) => { throw new Abort(kinds[kind] ?? `abort ${kind}`); },
    fmod: (a, b) => a % b,
    system_call: (number, ...words) => {
      const call = calls[number];
      if (!call) {
        if (process.env.RATTLE_WASM_CALLS && !unknown.has(number)) console.error(`no system call ${number}`);
        unknown.add(number);
        return BigInt(-ENOSYS);
      }
      try {
        return BigInt(call(...words));
      } catch (error) {
        if (error instanceof Exit) throw error;
        return BigInt(-(errors[error.code] ?? EIO));
      }
    },
  };
  it = new WebAssembly.Instance(new WebAssembly.Module(bytes), { host }).exports;

  // The arguments and the environment: their strings, then `argv` and `envp`, each with its null.
  const lists = [argv, Object.entries(env).map(([k, v]) => `${k}=${v}`)].map((all) =>
    all.map((s) => Buffer.from(s + "\0")));
  const size = (all) => all.reduce((sum, s) => sum + s.length, 0);
  const strings = size(lists[0]) + size(lists[1]);
  const pointers = 8 * (lists[0].length + lists[1].length + 2);
  let at = Number(it.map_pages(BigInt(pointers + strings)));
  let next = at + pointers;
  const bounds = [next, next + size(lists[0]), next + strings];
  for (const all of lists) {
    bounds.push(at);
    for (const s of all) {
      slice(next, s.length).set(s);
      view().setBigUint64(at, BigInt(next), true);
      at += 8;
      next += s.length;
    }
    at += 8;
  }
  bounds.push(at);
  bounds.forEach((bound, i) => view().setBigUint64(it.input_bounds() + 8 * i, BigInt(bound), true));
  return it;
}

export function run(bytes, options) {
  try {
    return load(bytes, options).start();
  } catch (error) {
    if (error instanceof Exit) return error.status;
    if (error instanceof Abort) {
      if (error.message !== kinds[0]) console.error(`aborted: ${error.message}`);
      return 134;
    }
    throw error;
  }
}

if (process.argv[1] && import.meta.url === new URL(`file://${fs.realpathSync(process.argv[1])}`).href) {
  const [file, ...rest] = process.argv.slice(2);
  process.exitCode = run(fs.readFileSync(file), { argv: [file, ...rest], env: process.env });
}

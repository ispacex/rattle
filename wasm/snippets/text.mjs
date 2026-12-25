// SPDX-License-Identifier: Apache-2.0
// Added in the ispacex/rattle fork; not part of the upstream release.

// node text.mjs HOST.js MODULE.wasm [--memory MIB] [--ms N] [--output BYTES] < INPUT
//
// Runs a module of ygg-rattle-wasm with text in and text out, and no files or network. The program runs in a worker,
// so that a limit on time can stop it, and the worker has no SharedArrayBuffer. HOST.js is ygg's host/host.js.

import fs from "node:fs";
import { Worker, isMainThread, parentPort, workerData } from "node:worker_threads";

/** Gives a module's memory a limit, or keeps a lower one of its own (`--max-memory` of ygg). `memory.grow` past it then fails. */
export function limitMemory(bytes, pages) {
  const number = (at) => {
    let value = 0, shift = 0, byte;
    do { byte = bytes[at++]; value += (byte & 127) * 2 ** shift; shift += 7; } while (byte & 128);
    return [value, at];
  };
  const leb = (n) => { const out = []; do { out.push((n % 128) | (n > 127 ? 128 : 0)); n = Math.floor(n / 128); } while (n); return out; };
  for (let at = 8; at < bytes.length; ) {
    const [size, start] = number(at + 1);
    if (bytes[at] === 5) {
      if (bytes[start] !== 1 || bytes[start + 1] > 1) throw new Error("not one memory of the module's own");
      const [least, next] = number(start + 2), own = bytes[start + 1] ? number(next)[0] : pages;
      const body = [1, 1, ...leb(least), ...leb(Math.min(own, pages))];
      return Buffer.concat([bytes.subarray(0, at), Buffer.from([5, ...leb(body.length), ...body]), bytes.subarray(start + size)]);
    }
    at = start + size;
  }
  throw new Error("the module has no memory of its own: it is one with threads");
}

if (isMainThread) {
  const [host, path, ...rest] = process.argv.slice(2);
  const limits = { memory: 256, ms: 2000, output: 1 << 20 };
  for (let i = 0; i < rest.length; i += 2) limits[rest[i].slice(2)] = Number(rest[i + 1]);
  const started = performance.now();
  const say = (end) => {
    clearTimeout(timer);
    process.stderr.write(`[${JSON.stringify(end)} ${(performance.now() - started).toFixed(0)} ms]\n`);
    void worker.terminate();
  };
  const worker = new Worker(new URL(import.meta.url), { workerData: { host, bytes: fs.readFileSync(path), input: fs.readFileSync(0), limits }, resourceLimits: { stackSizeMb: 4 } });
  const timer = setTimeout(() => say({ stopped: "time" }), limits.ms);
  worker.on("message", (it) => it.end ? say(it.end) : fs.writeSync(it.fd, it.bytes)).on("error", (error) => say({ error: error.message }));
} else {
  delete globalThis.SharedArrayBuffer;
  const { host, bytes, input, limits } = workerData;
  const { createHost, Exit, Abort, giveInputs, notesOf } = await import(host);
  const missing = new Set();
  let left = limits.output;
  let end;
  try {
    const module = new WebAssembly.Module(limitMemory(Buffer.from(bytes), limits.memory * 16));
    const its = createHost({
      input, onMissing: (name) => missing.add(name),
      write(fd, part) {
        if ((left -= part.length) < 0) throw new Exit("too much output");
        parentPort.postMessage({ fd, bytes: part });
      },
    });
    const { exports } = new WebAssembly.Instance(module, { rattle: its.rattle });
    its.attach(exports.memory);
    giveInputs(exports.memory, notesOf(module), ["snippet"], {});
    end = { status: exports.main() ?? 0, memory: exports.memory.buffer.byteLength };
  } catch (error) {
    if (error instanceof Exit) end = { status: error.message };
    else if (error instanceof Abort) end = { abort: error.kind, text: error.message };
    else end = { trap: `${error.name}: ${error.message}` };
  }
  parentPort.postMessage({ end: { ...end, missing: [...missing] } });
}

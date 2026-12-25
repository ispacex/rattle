// SPDX-License-Identifier: Apache-2.0
// Added in the ispacex/rattle fork; not part of the upstream release.

// node canister.mjs MODULE < INPUT: calls `run` of a module that research-ag's mir_to_wasm wrote, with the few
// functions of the Internet Computer that it imports.

import fs from "node:fs";

const argument = fs.readFileSync(0);
const reply = [];
let it;
const bytes = (at, size) => new Uint8Array(it.memory.buffer, Number(at), Number(size));
const ic0 = {
  msg_arg_data_size: () => BigInt(argument.length),
  msg_arg_data_copy: (to, from, size) => bytes(to, size).set(argument.subarray(Number(from), Number(from + size))),
  msg_reply_data_append: (at, size) => { reply.push(Buffer.from(bytes(at, size))); },
  msg_reply: () => {},
  trap: (at, size) => { throw new Error(Buffer.from(bytes(at, size)).toString()); },
};
it = new WebAssembly.Instance(new WebAssembly.Module(fs.readFileSync(process.argv[2])), { ic0 }).exports;
it["canister_query run"]();
process.stdout.write(Buffer.concat(reply));

// SPDX-License-Identifier: Apache-2.0
// Added in the ispacex/rattle fork; not part of the upstream release.

// node warm.mjs YGG FILE...: what a compile takes in a process that has already read the library.

const [ygg, ...files] = process.argv.slice(2);
const { mirOf } = await import(`${ygg}/src/rattle.ts`);
const { compile } = await import(`${ygg}/src/link.ts`);
for (const file of [...files, ...files, ...files, ...files]) {
  const start = performance.now(), mir = mirOf(file), middle = performance.now(), { bytes, missing } = compile(mir, {});
  console.log(`${file.split("/").pop()}: rattle ${(middle - start).toFixed(0)} ms, ygg ${(performance.now() - middle).toFixed(0)} ms, ${bytes.length} bytes, ${missing.length} missing, ${(process.memoryUsage().rss / 1e6).toFixed(0)} MB`);
}

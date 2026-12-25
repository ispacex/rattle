# wasm/ygg

A copy of [mozabes/ygg-rattle-wasm](https://github.com/mozabes/ygg-rattle-wasm) at commit
`4e50ba7c34d15c802cc1a7778440138b715a2aab` (24 December 2026), by Michael O'Brien, under the MIT license:
[ygg/LICENSE](ygg/LICENSE). It turns the MIR that the Rattle compiler writes into a WebAssembly module.

- The first commit of the folder is the original, unchanged, without its four compiled test programs
  (`test/fixtures/*.wasm.gz`). `test/make-fixtures.ts` makes them again.
- Changes after that are ours; `git log wasm/ygg` lists them.
- Our changes, one commit each:
  - `--max-memory` also limits a program without threads: its memory section gets a maximum (`src/link.ts`,
    `src/wasm.ts`). Upstream writes one only for shared memory. Without the option the module is as before.
- `src/mir.ts` reads the MIR format of Rattle commit `3237c149`. For another Rattle, change it and run
  `wasm/scripts/ygg_programs.sh` again: 856 of 861 programs passed with this version.
- Node runs the TypeScript as it is. The compiler has no packages at run time; those in `package.json` are for
  development only, and our scripts don't install them.

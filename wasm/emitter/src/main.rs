// SPDX-License-Identifier: Apache-2.0
// Added in the ispacex/rattle fork; not part of the upstream release.

//! rattle-wasm: a trusted WebAssembly backend for Rattle's MIR. Nothing here is proved.

mod arith;
mod emit;
mod mir;
mod program;
mod runtime;
mod types;
mod vectors;
mod wasm;

use std::process::ExitCode;

const USAGE: &str = "usage: rattle-wasm --output FILE [--main CRATE] [--export NAME=PATH]... [--stack BYTES]
           [--counts] [--no-names] MIR...

Each MIR is what `rattle mir` writes for one crate; give every crate of the program.
PATH is that of a function without generics, such as sample::arithmetic::add.";

fn run() -> Result<(), String> {
    let (mut output, mut main, mut exports, mut files) = (None, None, Vec::new(), Vec::new());
    let (mut stack, mut counts, mut names) = (8 << 20, false, true);
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        let mut value = || arguments.next().ok_or_else(|| format!("{argument} needs a value\n{USAGE}"));
        match argument.as_str() {
            "--output" => output = Some(value()?),
            "--main" => main = Some(mir::item_id(&[&value()?, "main"])),
            "--export" => {
                let it = value()?;
                let (name, path) = it.split_once('=').ok_or(USAGE)?;
                exports.push((name.to_string(), mir::item_id(&path.split("::").collect::<Vec<_>>())));
            }
            "--stack" => stack = value()?.parse().map_err(|_| USAGE)?,
            "--counts" => counts = true,
            "--no-names" => names = false,
            _ if argument.starts_with('-') => return Err(USAGE.into()),
            _ => files.push(argument),
        }
    }
    let output = output.ok_or(USAGE)?;
    let mut crates = Vec::new();
    for file in &files {
        let bytes = std::fs::read(file).map_err(|error| format!("{file}: {error}"))?;
        crates.push(mir::read_crate(&bytes).map_err(|error| format!("{file}: {error}"))?);
    }
    let mut program = program::Program::new(crates, counts);
    program.build(main, &exports, stack);
    let bytes = program.module.finish(names);
    std::fs::write(&output, &bytes).map_err(|error| format!("{output}: {error}"))?;
    eprintln!(
        "{output}: {} bytes, {} instances, {} bytes of data",
        bytes.len(),
        program.instance_count(),
        program.data_size()
    );
    for (what, count) in program.counts.iter().flatten() {
        println!("count {count} {what}");
    }
    for (what, count) in &program.missing {
        println!("missing {count} {what}");
    }
    Ok(())
}

fn main() -> ExitCode {
    // Types and bodies nest, and this walks them by recursion.
    let work = std::thread::Builder::new().stack_size(1 << 30).spawn(run);
    match work.unwrap().join().unwrap() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

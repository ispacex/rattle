# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# source tools.sh CACHE: puts the tools that the builds here need first on PATH, and installs the missing ones
# into CACHE. It needs curl, tar and a C compiler, and no rights on the machine.

tools=$(mkdir -p "$1/tools" && realpath "$1/tools")
mkdir -p "$tools/gnu"

# Some systems have another coreutils under the usual names, and GNU's under gnuNAME.
if ! sort --version 2> /dev/null | grep -q GNU; then
  for it in /usr/bin/gnu*; do
    [ -x "$it" ] && ln -sfn "$it" "$tools/gnu/$(basename "$it" | sed 's/^gnu//')"
  done
fi
export PATH=$tools/gnu:$PATH
sort --version | head -1

export RUSTUP_HOME=$tools/rustup CARGO_HOME=$tools/cargo
export PATH=$CARGO_HOME/bin:$PATH
if [ ! -x "$CARGO_HOME/bin/rustup" ]; then
  curl -fsSL https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu/rustup-init -o "$tools/rustup-init"
  chmod +x "$tools/rustup-init"
  "$tools/rustup-init" -y --no-modify-path --profile minimal --default-toolchain none > /dev/null
fi

if [ ! -x "$tools/node/bin/node" ]; then
  mkdir -p "$tools/node"
  curl -fsSL https://nodejs.org/dist/v24.11.0/node-v24.11.0-linux-x64.tar.xz | tar -xJ --strip-components=1 -C "$tools/node"
fi
if [ ! -x "$tools/wasmtime/wasmtime" ]; then
  mkdir -p "$tools/wasmtime"
  curl -fsSL https://github.com/bytecodealliance/wasmtime/releases/download/v38.0.3/wasmtime-v38.0.3-x86_64-linux.tar.xz |
    tar -xJ --strip-components=1 -C "$tools/wasmtime"
fi
export PATH=$tools/node/bin:$tools/wasmtime:$PATH

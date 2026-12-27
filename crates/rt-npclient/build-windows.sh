#!/bin/sh
# Cross-build the DLLs and bridge on NixOS into target/win/dist. See README.md.
exec nix-shell -p rustup pkgsCross.mingwW64.stdenv.cc pkgsCross.mingw32.stdenv.cc --run '
set -e
cd "'"$(cd "$(dirname "$0")/../.." && pwd)"'"
export RUSTUP_HOME="${RUSTYTRACK_RUSTUP_HOME:-$HOME/.cache/rustytrack/rustup}"
rustup toolchain install stable --profile minimal -c clippy \
    -t x86_64-pc-windows-gnu -t i686-pc-windows-gnu
pthreads() { nix build --no-link --print-out-paths "nixpkgs#pkgsCross.$1.windows.pthreads"; }
export CARGO_TARGET_DIR="$PWD/target/win"
mcf() { nix build --no-link --print-out-paths "nixpkgs#pkgsCross.$1.windows.mcfgthreads^out"; }
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export CARGO_TARGET_I686_PC_WINDOWS_GNU_LINKER=i686-w64-mingw32-gcc
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-L native=$(pthreads mingwW64)/lib -L native=$(mcf mingwW64)/lib -C target-feature=+crt-static -C link-arg=-Wl,-Bstatic -C link-arg=-lmcfgthread -C link-arg=-lkernel32 -C link-arg=-lntdll -C link-arg=-Wl,--enable-stdcall-fixup"
export CARGO_TARGET_I686_PC_WINDOWS_GNU_RUSTFLAGS="-L native=$(pthreads mingw32)/lib -L native=$(mcf mingw32)/lib -C target-feature=+crt-static -C link-arg=-Wl,-Bstatic -C link-arg=-lmcfgthread -C link-arg=-lssp -C link-arg=-ladvapi32 -C link-arg=-lmsvcrt -C link-arg=-lkernel32 -C link-arg=-lntdll -C link-arg=-Wl,--enable-stdcall-fixup"
for t in x86_64 i686; do
    rustup run stable cargo build --release -p rt-npclient --target $t-pc-windows-gnu --lib --bins --examples
done
dist="$CARGO_TARGET_DIR/dist"
mkdir -p "$dist"
x64="$CARGO_TARGET_DIR/x86_64-pc-windows-gnu/release"
x86="$CARGO_TARGET_DIR/i686-pc-windows-gnu/release"
cp "$x64/rt_npclient.dll" "$dist/NPClient64.dll"
cp "$x64/rt_npclient.dll" "$dist/FreeTrackClient64.dll"
cp "$x86/rt_npclient.dll" "$dist/NPClient.dll"
cp "$x86/rt_npclient.dll" "$dist/FreeTrackClient.dll"
cp "$x64/rustytrack-ft-bridge.exe" "$dist/"
'

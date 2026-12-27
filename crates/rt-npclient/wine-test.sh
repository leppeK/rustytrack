#!/bin/sh
# End-to-end check under Wine: a Linux writer publishes a pose, Windows probes
# read it through the DLLs and the bridge. Run build-windows.sh first.
exec nix shell nixpkgs#wineWow64Packages.stable -c nix-shell "$(dirname "$0")/../../shell.nix" --run '
set -e
cd "'"$(cd "$(dirname "$0")/../.." && pwd)"'"
cargo build -q -p rt-npclient --example write_pose
work=$(mktemp -d)
export WINEPREFIX="$work/prefix" WINEDEBUG=-all WINEDLLOVERRIDES="mscoree,mshtml="
trap "kill \$writer 2>/dev/null; wineserver -k; rm -rf $work" EXIT
wineboot -i >/dev/null 2>&1
dist="$PWD/target/win/dist"
x64="$PWD/target/win/x86_64-pc-windows-gnu/release/examples/dll_probe.exe"
x86="$PWD/target/win/i686-pc-windows-gnu/release/examples/dll_probe.exe"
target/debug/examples/write_pose "$work/pose.shm" 120 & writer=$!
sleep 1

echo "== env var (Unix path), 64-bit"
RUSTYTRACK_SHM="$work/pose.shm" wine "$x64" "$dist/NPClient64.dll"
echo "== env var (Unix path), 32-bit"
RUSTYTRACK_SHM="$work/pose.shm" wine "$x86" "$dist/NPClient.dll"

echo "== rustytrack-shm.txt next to the DLL"
cp "$dist/FreeTrackClient64.dll" "$work/"
printf "Z:%s\r\n" "$work/pose.shm" | tr / "\\\\" > "$work/rustytrack-shm.txt"
wine "$x64" "$work/FreeTrackClient64.dll"

echo "== bridge"
RUSTYTRACK_SHM="$work/pose.shm" wine "$dist/rustytrack-ft-bridge.exe" & bridge=$!
sleep 3
RUSTYTRACK_SHM="$work/pose.shm" wine "$x64" "$dist/NPClient64.dll" --bridge
RUSTYTRACK_SHM="$work/pose.shm" wine "$x86" "$dist/NPClient.dll" --bridge
kill $bridge 2>/dev/null || true
wine taskkill /f /im rustytrack-ft-bridge.exe >/dev/null 2>&1 || true

echo "== bridge --wait-pid"
wine ping -n 8 127.0.0.1 >/dev/null 2>&1 &
sleep 2
pid=$(wine tasklist 2>/dev/null | tr -d "\r" | awk -F"[, ]+" "tolower(\$1) ~ /^ping/ {print \$2; exit}")
echo "parent pid $pid"
RUSTYTRACK_SHM="$work/pose.shm" timeout 30 wine "$dist/rustytrack-ft-bridge.exe" --wait-pid "$pid"
echo "bridge exited with parent"
'

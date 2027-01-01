#!/usr/bin/env bash
# Builds the Windows download: dist/vant-VERSION-windows-x64.zip, without paths of this computer in the program.
set -e
cd "$(dirname "$0")"
home=$(cygpath -w "${CARGO_HOME:-$HOME/.cargo}"); here=$(cygpath -w "$PWD"); rust=$(cygpath -w "$(rustc --print sysroot)")
export CARGO_ENCODED_RUSTFLAGS="$(printf -- '--remap-path-prefix=%s=cargo\x1f--remap-path-prefix=%s=vant\x1f--remap-path-prefix=%s=rust' "$home" "$here" "$rust")"
cargo build --release -j4 --target-dir target/public
version=$(sed -n 's/^version = "\(.*\)"/\1/p' compiler/Cargo.toml | head -1)
out=dist/vant-$version-windows-x64
mkdir -p "$out"
cp target/public/release/vant.exe LICENSE README.md VANT_AGENT_GUIDE.md "$out/"
if strings -a "$out/vant.exe" | grep -qiF "$(cygpath -w "$HOME")"; then echo "the program still contains local paths"; exit 1; fi
(cd dist && /c/Windows/System32/tar.exe -a -cf "$(basename "$out").zip" "$(basename "$out")")
sha256sum "$out.zip"

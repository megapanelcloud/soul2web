#!/usr/bin/env bash
# Builds the plugin for this machine and packs dist/soul2web-<version>.soul with its checksum.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' plugin.toml)
crate=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
if [[ "$version" != "$crate" ]]; then
    echo "plugin.toml has version $version, Cargo.toml $crate" >&2
    exit 1
fi

target=$(rustc -vV | sed -n 's/^host: //p')
case "$target" in
    *windows*) library=soul2web.dll ;;
    *darwin*) library=libsoul2web.dylib ;;
    *) library=libsoul2web.so ;;
esac

out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT

# Paths of this machine do not belong into a package. A target folder of its own keeps the
# different flags from rebuilding everything in target/release.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$PWD=soul2web --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo --remap-path-prefix=$HOME=home"
# With cargo-zigbuild a Linux package also runs on older distributions (glibc 2.28, as the
# server itself).
build=(cargo build)
built=target/package/release
if [[ "$target" == *-linux-gnu ]] && command -v cargo-zigbuild >/dev/null; then
    build=(cargo zigbuild --target "$target.2.28")
    built="target/package/$target/release"
fi
"${build[@]}" --locked --release --package soul2web --target-dir target/package
mkdir -p "$out/native/$target" "$out/docs" dist
cp "$built/$library" "$out/native/$target/"
cp plugin.toml README.md CHANGELOG.md AGENTS.md LICENSE THIRD_PARTY_LICENSES "$out/"
cp docs/*.md "$out/docs/"
cp -r docs/images "$out/docs/"
cp -r lang "$out/"
cp "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" "$out/RUST_STANDARD_LIBRARY.html"

file="soul2web-$version.soul"
rm -f "dist/$file"
(cd "$out" && zip -X -q -r -9 "$OLDPWD/dist/$file" .)
(cd dist && sha256sum "$file" > SHA256SUMS)
unzip -l "dist/$file"

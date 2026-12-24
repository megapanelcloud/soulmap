#!/usr/bin/env bash
# Builds dist/soulmap-<version>.soul and dist/SHA256SUMS, for the platform it runs on or for the
# given ones:
#   ./scripts/package.sh [x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu ...]
# With cargo-zigbuild (and zig) the Linux libraries run from glibc 2.28 on, like the server.
set -euo pipefail
cd "$(dirname "$0")/.."
[ -f assets/web/index.html ] || ./scripts/build-webapp.sh
version=$(sed -n 's/^version = "\(.*\)"/\1/p' plugin.toml)
crate=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
if [[ "$version" != "$crate" ]]; then
    echo "plugin.toml has version $version, Cargo.toml $crate" >&2
    exit 1
fi
[ $# -gt 0 ] || set -- "$(rustc -vV | sed -n 's/^host: //p')"

# Paths of this machine do not belong into a package. A target folder of its own keeps the
# different flags from rebuilding everything in target/release.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$PWD=soulmap --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo --remap-path-prefix=$HOME=home"
targets=${CARGO_TARGET_DIR:-target}/package

package=$(mktemp -d)
trap 'rm -rf "$package"' EXIT
mkdir -p dist "$package/docs/images"
cp -r plugin.toml lang LICENSE NOTICE.md THIRD_PARTY_LICENSES README.md CHANGELOG.md "$package/"
cp docs/*.md "$package/docs/"
cp docs/images/icon.png "$package/docs/images/"
cp "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" "$package/RUST_STANDARD_LIBRARY.html"
for target in "$@"; do
    if [[ $target == *-linux-gnu ]] && command -v cargo-zigbuild > /dev/null; then
        cargo zigbuild --release --locked --target "$target.2.28" --target-dir "$targets"
    else
        cargo build --release --locked --target "$target" --target-dir "$targets"
    fi
    mkdir -p "$package/native/$target"
    for library in libsoulmap.so libsoulmap.dylib soulmap.dll; do
        built="$targets/$target/release/$library"
        [ ! -f "$built" ] || cp "$built" "$package/native/$target/"
    done
    if [[ $target == *-linux-gnu ]] && command -v objdump > /dev/null; then
        needs=$(objdump -T "$package/native/$target/libsoulmap.so" 2> /dev/null |
            grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1 || true)
        echo "$target needs ${needs:-an unknown glibc}"
        [[ $needs == GLIBC_2.28 || -z $needs || $(printf '%s\n' "$needs" GLIBC_2.28 | sort -V | tail -1) == GLIBC_2.28 ]] ||
            echo "warning: older systems cannot load it; install cargo-zigbuild" >&2
    fi
done
file="soulmap-$version.soul"
rm -f "dist/$file"
(cd "$package" && python3 -m zipfile -c "$OLDPWD/dist/$file" ./*)
(cd dist && sha256sum "$file" > SHA256SUMS)
echo "dist/$file"

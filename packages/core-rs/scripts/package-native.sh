#!/bin/sh
set -eu

cd "$(dirname "$0")/.."
mkdir -p target
stage=$(mktemp -d target/native.XXXXXXXX)
trap 'rm -rf "$stage"' EXIT
crate="$stage/braccato-core-rs"
mkdir -p "$crate/lyrics-values"

# Cargo's registry packaging cannot preserve our private path dependency.
sed 's|"\.\./theme-compiler/values"|"lyrics-values"|' Cargo.toml > "$crate/Cargo.toml"
grep -Fq 'path = "lyrics-values"' "$crate/Cargo.toml" || {
    echo "Could not relocate lyrics-values in Cargo.toml" >&2
    exit 1
}
cp -R src fonts examples build.rs Cargo.lock README.md EXPRESSIVE.md ../../LICENSE "$crate/"
cp -R ../theme-compiler/values/Cargo.toml ../theme-compiler/values/src "$crate/lyrics-values/"

tar -czf "$stage/braccato-core-rs.tar.gz" -C "$stage" braccato-core-rs
mv "$stage/braccato-core-rs.tar.gz" target/
echo "Created target/braccato-core-rs.tar.gz"

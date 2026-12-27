#!/usr/bin/env bash
# Write the licenses of everything built into the pds program to a file. The
# release workflow puts it in every download. Needs cargo-about 0.9 and python3.
#
#   bash licenses/generate.sh THIRD-PARTY-LICENSES.txt
set -euo pipefail

# ONNX Runtime comes prebuilt through the ort-sys crate, so its notices are not
# in any crate. When ort-sys moves to a new version, update these three.
ort_version=1.31.0
ort_license_sha256=2f07c72751aed99790b8a4869cf2311df85a860b22ded05fa22803587a48922c
ort_notices_sha256=143764b952fdb1a7c69ce653bfba74a7744d6a8a573bfb73e235fba356c83de3

mkdir -p "$(dirname "$1")"
out=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cargo metadata --locked --format-version 1 >"$work/metadata.json"
crate_dir() {
  python3 -c 'import json, os, sys
print(next(os.path.dirname(p["manifest_path"]) for p in json.load(open(sys.argv[1]))["packages"] if p["name"] == sys.argv[2]))' \
    "$work/metadata.json" "$1"
}

if ! grep -q "@$ort_version/" "$(crate_dir ort-sys)/build/download/dist.tsv"; then
  echo "ort-sys no longer uses ONNX Runtime $ort_version; update $0" >&2
  exit 1
fi
# fetch <file> <sha256>
fetch() {
  curl -fsSL --retry 3 -o "$work/$1" "https://raw.githubusercontent.com/microsoft/onnxruntime/v$ort_version/$1"
  python3 -c 'import hashlib, sys
sys.exit(hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest() != sys.argv[2])' "$work/$1" "$2" ||
    { echo "$1 does not have the expected checksum" >&2; exit 1; }
}
fetch LICENSE "$ort_license_sha256"
fetch ThirdPartyNotices.txt "$ort_notices_sha256"

cargo about generate --locked --fail -c licenses/about.toml licenses/about.hbs -o "$work/crates.txt"

part() { printf '\n\n################################################################################\n# %s\n################################################################################\n\n' "$1"; }
{
  echo "pds is under the MIT license (see LICENSE). It includes the software below,"
  echo "each under its own license. Source code is at the links given."
  echo
  echo "The Rust standard library is copyright The Rust Project Contributors, under the"
  echo "MIT or Apache-2.0 license: https://github.com/rust-lang/rust"
  part "ONNX Runtime $ort_version  https://github.com/microsoft/onnxruntime"
  cat "$work/LICENSE"
  part "Oniguruma  https://github.com/kkos/oniguruma"
  cat "$(crate_dir onig_sys)/oniguruma/COPYING"
  part "Rust crates"
  cat "$work/crates.txt"
  part "Software included in ONNX Runtime"
  cat "$work/ThirdPartyNotices.txt"
} >"$out"
echo "wrote $out"

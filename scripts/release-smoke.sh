#!/usr/bin/env bash
# 配布バイナリのスモークテスト: Rust 環境なしで起動し、最小の作画と書き出しができることを確かめる。
# 使い方: scripts/release-smoke.sh <バイナリのあるディレクトリ> [拡張子(.exe など)]
set -euo pipefail

bin_dir=$1
ext=${2:-}
dotwright="$bin_dir/dotwright$ext"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

"$dotwright" --version
"$dotwright" --help > /dev/null
"$bin_dir/dotwright-mcp$ext" --version
"$bin_dir/dotwright-web$ext" --version

file="$work/smoke.paint"
"$dotwright" --file "$file" new --width 8 --height 8 > /dev/null
"$dotwright" --file "$file" draw rect --x 1 --y 1 --width 6 --height 6 --color '#ff0000' --fill > /dev/null
"$dotwright" --file "$file" export --output "$work/smoke.png" > /dev/null
info=$("$dotwright" --file "$file" analyze)
case "$info" in
  *'"non_transparent_bbox":{"height":6,"width":6,"x":1,"y":1}'*) ;;
  *) echo "unexpected analyze output: $info" >&2; exit 1 ;;
esac
test -s "$work/smoke.png"
echo "smoke test passed"

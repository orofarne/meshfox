#!/usr/bin/env bash
# The Cloudflare Pages "Build command" of the in-browser editor project: it
# does not build anything, it downloads the editor-bundle.tar.gz the Release
# workflow attached to the latest GitHub release (a plain static site plus the
# `_headers` file Pages reads) and unpacks it into ./editor-dist, the project's
# "Build output directory". The bundle is built in CI because Pages has no
# Rust toolchain; same idea as scripts/build-site.sh.
set -euo pipefail

out=editor-dist
rm -rf "$out"
mkdir -p "$out"
curl --proto '=https' --tlsv1.2 -fsSL -o /tmp/editor-bundle.tar.gz \
    "https://github.com/orofarne/meshfox/releases/latest/download/editor-bundle.tar.gz"
tar xzf /tmp/editor-bundle.tar.gz -C "$out"
[[ -f "$out/index.html" ]]
[[ -f "$out/_headers" ]]
echo "$(find "$out" -type f | wc -l) files, $(du -sh "$out" | cut -f1)"

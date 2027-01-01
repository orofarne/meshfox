#!/usr/bin/env bash
# Builds the static meshfox.orofarne.net site. This is the Cloudflare Pages
# "Build command" — instead of compiling meshfox-cli from source (Pages has
# no Rust preinstalled and no cross-build cache between runs), it grabs the
# latest tagged GitHub release's prebuilt Linux x86_64 binary, which is what
# Pages' build containers run on.
set -euo pipefail

# Cloudflare Pages checks out a *shallow* clone (one commit) by default —
# confirmed community-known behavior, no per-project setting to turn it off.
# `--sitemap-git-dates` below needs each canvas's own real last-commit date
# (`git log -1 --format=%cI -- <path>`), not just whatever single commit
# Pages happened to build from — a shallow clone would silently give every
# page the *same*, wrong `<lastmod>` (the build commit's date) instead of
# erroring, so this has to run before `meshfox static`, not be discovered
# missing after. `--unshallow` on an already-full clone (e.g. a local run of
# this script) is a documented no-op error from git itself — `|| true`
# swallows exactly that, nothing else (the actual fetch's own network/auth
# failures still surface, since they happen before that exit).
if [[ "$(git rev-parse --is-shallow-repository)" = "true" ]]; then
    git fetch --unshallow || true
fi

curl --proto '=https' --tlsv1.2 -fsSL -o /tmp/meshfox.tar.gz "https://github.com/orofarne/meshfox/releases/latest/download/meshfox-x86_64-unknown-linux-gnu.tar.gz"
tar xzf /tmp/meshfox.tar.gz -C /tmp
# examples/tables.canvas.md's `display="table"` nodes are rendered by the
# DuckDB CLI (`meshfox static` fails the build without it), and two of them
# point at big generated files (events.csv / events.parquet — gitignored), so
# fetch duckdb and run the canvas's own generate/to-parquet blocks first.
# Pinned: bump deliberately instead of breaking the deploy on a new release.
DUCKDB_VERSION=v1.3.2
curl --proto '=https' --tlsv1.2 -fsSL -o /tmp/duckdb.zip "https://github.com/duckdb/duckdb/releases/download/${DUCKDB_VERSION}/duckdb_cli-linux-amd64.zip"
python3 -m zipfile -e /tmp/duckdb.zip /tmp/duckdb-cli
chmod +x /tmp/duckdb-cli/duckdb
export PATH="/tmp/duckdb-cli:$PATH" # meshfox static and the to-parquet block both call plain `duckdb`
/tmp/x86_64-unknown-linux-gnu/meshfox \
    run --canvas examples/tables.canvas.md events-parquet-source to-parquet

# CI moves the `site` branch only after publishing the release built from the
# same commit, so the downloaded binary knows every flag used here.
/tmp/x86_64-unknown-linux-gnu/meshfox static SITE.canvas.md --template "${MESHFOX_SITE_TEMPLATE:-./site-template-paper}" --out ./site-dist --force \
    --copy-files --recursive --sitemap --sitemap-git-dates --pretty-urls --routes routes.toml

# Permanent redirects from the addresses of the earlier, README-based site.
# Only after a successful build: `set -e` stops the script before this.
cp _redirects ./site-dist/_redirects

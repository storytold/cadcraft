#!/usr/bin/env bash
# Fetch storytold/cadcraft-corpus at the commit pinned in crates/io/corpus/pin, check that every
# drawing in it is listed in its SHA256SUMS and matches, and export CADCRAFT_CORPUS_DIR for the
# steps that follow (through $GITHUB_ENV). Run from the repository root; nothing fetched is run.
#
# The pin is a full 40-hex commit of the public corpus repository. To move it, see
# docs/file-format-parity.md ("Corpus baseline").
set -euo pipefail

pin=$(tr -d '[:space:]' < crates/io/corpus/pin)
if ! [[ "$pin" =~ ^[0-9a-f]{40}$ ]]; then
    echo "crates/io/corpus/pin must hold one full 40-digit commit hash, not '$pin'" >&2
    exit 1
fi

dir=$(mktemp -d "${RUNNER_TEMP:-/tmp}/cadcraft-corpus.XXXXXXXX")
# Remove only the fresh directory we own on failure. On success the next step needs it.
trap 'rm -rf -- "$dir"' EXIT
git -C "$dir" init --quiet
git -C "$dir" remote add origin https://github.com/storytold/cadcraft-corpus.git
git -C "$dir" fetch --quiet --depth=1 origin "$pin"
git -C "$dir" checkout --quiet --detach FETCH_HEAD
if [[ "$(git -C "$dir" rev-parse HEAD)" != "$pin" ]]; then
    echo "fetched a commit other than the pin $pin" >&2
    exit 1
fi

cd "$dir"
# Every drawing the harness would open (the whole checkout, hidden folders skipped) listed and unchanged:
# the corpus's own rule, checked here without running its scripts.
listed=$(sed 's/^[0-9a-f]* [ *]//' SHA256SUMS | LC_ALL=C sort)
found=$(find . -mindepth 1 -type d -name '.*' -prune -o -type f \( -iname '*.dxf' -o -iname '*.dwg' \) -print | sed 's|^\./||' | LC_ALL=C sort)
if [[ "$listed" != "$found" ]]; then
    echo "SHA256SUMS does not list exactly the drawings of the corpus at $pin" >&2
    exit 1
fi
sha256sum --quiet -c SHA256SUMS

echo "corpus $pin: $(printf '%s\n' "$found" | grep -c .) drawings"
if [[ -n "${GITHUB_ENV:-}" ]]; then
    echo "CADCRAFT_CORPUS_DIR=$dir" >> "$GITHUB_ENV"
fi
trap - EXIT

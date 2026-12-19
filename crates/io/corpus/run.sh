#!/usr/bin/env bash
# Run the corpus round trip against the committed baseline (crates/io/corpus/baseline.json) and
# leave the report in corpus-report/. The report goes to the job summary too, so a failing run, which
# uploads no artifact, still shows it. Needs CADCRAFT_CORPUS_DIR (crates/io/corpus/fetch.sh).
# Run from the repository root.
set -uo pipefail

: "${CADCRAFT_CORPUS_DIR:?CADCRAFT_CORPUS_DIR is not set: run crates/io/corpus/fetch.sh first}"
out=corpus-report
rm -rf "$out" || exit 1
mkdir -p "$out" || exit 1

# The log is printed as it is written, so a job that times out still shows how far it got.
cargo xtask corpus "$CADCRAFT_CORPUS_DIR" --out "$out" --baseline crates/io/corpus/baseline.json 2>&1 | tee "$out/run.log"
statuses=("${PIPESTATUS[@]}")
status=${statuses[0]}
if (( statuses[1] != 0 )) || [[ ! -f "$out/run.log" ]]; then
    echo "Could not write $out/run.log" >&2
    exit 1
fi
if (( status == 0 )) && [[ ! -s "$out/report.md" || ! -r "$out/report.md" ]]; then
    echo "Corpus completed without a readable report at $out/report.md" >&2
    status=1
fi

if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
    {
        echo "## Corpus round trip (corpus $(tr -d '[:space:]' < crates/io/corpus/pin))"
        echo
        if [[ "$status" -eq 0 ]]; then
            echo "Matches the baseline."
        else
            echo "**The run failed (exit $status): a file does worse than the baseline records, or the run stopped before the check.**"
        fi
        echo
        echo '```'
        # From the baseline check on; when there is none (the build or the harness failed first), the end of the log.
        body=$(awk '/^(baseline:|error: roundtrip:)/ {p=1} p' "$out/run.log" | head -n 200)
        if [[ -z "$body" ]]; then body=$(tail -n 40 "$out/run.log"); fi
        printf '%s\n' "$body"
        echo '```'
        echo
        # A job summary may hold 1 MiB: the report is cut well below that (it is whole in report.md),
        # and a character cut in half is dropped.
        if [[ -f "$out/report.md" ]]; then head -c 600000 "$out/report.md" | iconv -f UTF-8 -t UTF-8 -c; fi
    } >> "$GITHUB_STEP_SUMMARY" || exit 1
fi
exit "$status"

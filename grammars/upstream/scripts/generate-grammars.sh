#!/usr/bin/env sh
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
expected_version='ts-bnf-tool 0.6.0-beta.3'

if ! command -v ts-bnf-tool >/dev/null 2>&1; then
    printf '%s\n' \
        'ts-bnf-tool is required; install it with:' \
        '  cargo install ts-bnf-tool --version 0.6.0-beta.3 --locked' >&2
    exit 127
fi

actual_version=$(ts-bnf-tool --version)
if [ "$actual_version" != "$expected_version" ]; then
    printf 'expected %s, found %s\n' "$expected_version" "$actual_version" >&2
    exit 1
fi

cd "$root"

for dialect in qvt_operational qvt_relations qvt_core; do
    output_dir="$root/generated/$dialect"
    mkdir -p "$output_dir"
    ts-bnf-tool convert \
        --no-check \
        --name "$dialect" \
        "bnf/$dialect.bnf" \
        > "$output_dir/grammar.js"
done

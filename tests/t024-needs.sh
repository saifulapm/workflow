#!/usr/bin/env bash
# tests/needs.sh names every tool the shell suite needs and the machine
# lacks, all at once, before any test runs: a verify went red in Rust twice
# before its third run found 19 hubweb files red on a missing worker-build.
source "$(dirname -- "$0")/lib.sh"
t_init

# A copy of the repo's top as needs.sh reads it, and a PATH of fakes.
r=$T_TMP/r
mkdir -p "$r/tests" "$r/hubweb/node_modules/.bin" "$T_TMP/sys/lib/rustlib/wasm32-unknown-unknown" "$T_TMP/fake"
cp "$WF_ROOT/tests/needs.sh" "$r/tests/"
fake() { printf '#!/bin/sh\n%s\n' "$2" | write_exec "$1"; }
printf '[dependencies]\nworker = "0.8.7"\n' >"$r/hubweb/Cargo.toml"
fake "$r/hubweb/node_modules/.bin/cf" 'exit 0'
fake "$r/hubweb/node_modules/.bin/wrangler" 'exit 0'
for tool in dirname sed; do ln -s "$(command -v "$tool")" "$T_TMP/fake/$tool"; done
for tool in python3 node curl openssl flock setsid jq; do fake "$T_TMP/fake/$tool" 'exit 0'; done
fake "$T_TMP/fake/worker-build" 'echo 0.8.7'
fake "$T_TMP/fake/rustc" "echo $T_TMP/sys"
needs() { PATH=$T_TMP/fake "$BASH" "$r/tests/needs.sh" 2>&1; }

out=$(needs); rc=$?
is "$rc" 0 "a machine with every tool passes"
is "$out" "" "and prints nothing"

fake "$T_TMP/fake/worker-build" 'echo 0.8.6'
rm "$T_TMP/fake/python3" "$r/hubweb/node_modules/.bin/cf"
rmdir "$T_TMP/sys/lib/rustlib/wasm32-unknown-unknown"
out=$(needs); rc=$?
is "$rc" 1 "a machine missing tools fails"
like "$out" 'worker-build 0.8.7' "it names worker-build at the version hubweb pins"
like "$out" 'hubweb/node_modules' "it names hubweb's node_modules"
like "$out" 'python3' "it names python3"
like "$out" 'wasm32-unknown-unknown' "it names the wasm target"

rm "$T_TMP/fake/worker-build" "$T_TMP/fake/jq" "$r/hubweb/node_modules/.bin/wrangler"
fake "$r/hubweb/node_modules/.bin/cf" 'exit 0'
out=$(needs)
like "$out" 'worker-build 0.8.7' "a worker-build not on PATH is named too"
like "$out" 'jq' "it names jq, which t100 runs"
like "$out" 'hubweb/node_modules' "a hubweb without wrangler is named"

like "$(sed -n '1,/^total=0/p' "$WF_ROOT/tests/run.sh")" '\[ -n "\$pattern" \] [|][|] bash "\$root/tests/needs.sh"' \
	"run.sh runs needs.sh before a whole run, and not before one file's"

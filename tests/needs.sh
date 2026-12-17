#!/usr/bin/env bash
# Name every tool the shell suite needs and this machine lacks, before any
# test runs. A verify once went red in a Rust crate twice before its third
# run found 19 hubweb files red on `worker-build: command not found`.
#
#   tests/needs.sh     # prints one line per missing tool, exits 1 if any

cd -- "$(dirname -- "$0")/.." || exit 1

missing=()

for tool in python3 node curl openssl flock setsid jq; do
	command -v "$tool" >/dev/null 2>&1 || missing+=("$tool")
done

# worker-build must match the worker crate hubweb builds against.
want=$(sed -n 's/^worker = "\(.*\)"$/\1/p' hubweb/Cargo.toml)
have=$(worker-build --version 2>/dev/null)
have=${have##* }
if [ "$have" != "$want" ]; then
	missing+=("worker-build $want (cargo install worker-build --version $want --locked)")
fi

sysroot=$(rustc --print sysroot 2>/dev/null)
if [ ! -d "$sysroot/lib/rustlib/wasm32-unknown-unknown" ]; then
	missing+=("the wasm32-unknown-unknown target (rustup target add wasm32-unknown-unknown)")
fi

if [ ! -x hubweb/node_modules/.bin/cf ] || [ ! -x hubweb/node_modules/.bin/wrangler ]; then
	missing+=("hubweb/node_modules (pnpm -C hubweb install --frozen-lockfile)")
fi

[ ${#missing[@]} -eq 0 ] && exit 0
printf 'the shell suite needs what this machine lacks:\n'
printf '  %s\n' "${missing[@]}"
exit 1

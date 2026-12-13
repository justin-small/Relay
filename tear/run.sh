#!/bin/sh
# Run every tear test: the properties, then each model test. Exit 1 if any fails. Extra arguments go to `tear test`.
cd "$(dirname "$0")" || exit 3
[ -x node_modules/.bin/tear ] || npm ci --silent || exit 3
status=0
cargo test --quiet || status=1
cargo build --quiet || exit 3
for id in lockout hub-viewers settings-no-lost-update accounts-lifecycle password-reset-race pin-reset-race pin-burst; do
    node_modules/.bin/tear test --host target/debug/relay-tear --test "$id" --seed 1 --runs 100 "$@" || status=1
done
exit $status

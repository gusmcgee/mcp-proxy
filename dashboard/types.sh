#!/bin/sh
# Write src/api.gen.ts from the backend's description of /api. With --check, only say whether it's up to date.
set -e
cd "$(dirname "$0")"
description=$(cd ../backend && cargo run --quiet --locked --bin openapi)
echo "$description" | node_modules/.bin/openapi-typescript --output src/api.gen.ts "$@"

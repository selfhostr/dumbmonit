#!/usr/bin/env bash
# Runs Plimail's push relay test cases (apps/push-relay) against the Rust relay, over HTTP.
#
#   crates/push-relay/compat/run-plimail-tests.sh [PLIMAIL_CHECKOUT]
#
# - PLIMAIL_CHECKOUT: an existing Plimail clone (its HEAD is exported, nothing is written into it).
#   Without it the script clones $PLIMAIL_GIT at $PLIMAIL_REF.
# - RELAY_BIN: a STATIC (musl) dumbmonit-push-relay binary to test. Without it the script builds the
#   relay image (crates/push-relay/Dockerfile) and takes the binary out of it.
# - BASELINE=1: also runs Plimail's own in-process suite first, to show the same cases pass on the
#   TypeScript relay.
#
# Needs docker and git; runs in $NODE_IMAGE (the Node image Plimail builds with), as the calling user.
# Heavy (image build + pnpm install): run it on the build VM, one job at a time.
set -euo pipefail

REPO=$(cd "$(dirname "$0")/../../.." && pwd)
COMPAT="$REPO/crates/push-relay/compat/plimail"
PLIMAIL_GIT=${PLIMAIL_GIT:-git@vps01:selfhostr/plimail.git}
PLIMAIL_REF=${PLIMAIL_REF:-local/integration}
NODE_IMAGE=${NODE_IMAGE:-node:22.23.5-alpine3.24@sha256:1314fb30ec37592d5845e5a160d522c0e680972aa534549940b8d73bde88481a}
IMAGE_TAG=${IMAGE_TAG:-dumbmonit-push-relay:compat}

WORK=$(mktemp -d)
cleanup() { rm -rf "$WORK"; }
trap cleanup EXIT

echo "== Plimail sources"
mkdir -p "$WORK/plimail"
if [ $# -ge 1 ]; then
  git -C "$1" archive --format=tar HEAD | tar -x -C "$WORK/plimail"
  echo "   from $1 ($(git -C "$1" rev-parse --short HEAD))"
else
  git clone --quiet --depth 1 -b "$PLIMAIL_REF" "$PLIMAIL_GIT" "$WORK/plimail"
  echo "   $PLIMAIL_GIT $PLIMAIL_REF ($(git -C "$WORK/plimail" rev-parse --short HEAD))"
fi
RELAY_DIR="$WORK/plimail/apps/push-relay"
[ -f "$RELAY_DIR/test/helpers.ts" ] || { echo "no apps/push-relay/test/helpers.ts in this Plimail tree" >&2; exit 1; }
mkdir -p "$RELAY_DIR/test-rust"
cp "$COMPAT"/*.ts "$RELAY_DIR/test-rust/"

echo "== Rust relay binary"
mkdir -p "$WORK/bin"
if [ -n "${RELAY_BIN:-}" ]; then
  cp "$RELAY_BIN" "$WORK/bin/dumbmonit-push-relay"
else
  docker build --quiet -f "$REPO/crates/push-relay/Dockerfile" -t "$IMAGE_TAG" "$REPO" >/dev/null
  cid=$(docker create "$IMAGE_TAG")
  docker cp "$cid:/dumbmonit-push-relay" "$WORK/bin/dumbmonit-push-relay" >/dev/null
  docker rm "$cid" >/dev/null
fi
chmod 755 "$WORK/bin/dumbmonit-push-relay"

PNPM=$(sed -n 's/.*"packageManager": *"pnpm@\([^"]*\)".*/\1/p' "$WORK/plimail/package.json")
PNPM=${PNPM:-12.25.1}

BASELINE_CMD=true
if [ "${BASELINE:-0}" = 1 ]; then
  BASELINE_CMD='echo "== Plimail suite on the TypeScript relay" && $PNPM_BIN exec vitest run'
fi

echo "== Tests (pnpm $PNPM, $NODE_IMAGE)"
docker run --rm \
  --user "$(id -u):$(id -g)" \
  -e HOME=/tmp \
  -e CI=1 \
  -e NO_COLOR=1 \
  -e RELAY_BIN=/relay/dumbmonit-push-relay \
  -e PNPM="$PNPM" \
  -e BASELINE_CMD="$BASELINE_CMD" \
  -v "$WORK/plimail:/repo" \
  -v "$WORK/bin:/relay:ro" \
  -w /repo \
  "$NODE_IMAGE" \
  sh -euc '
    npm install --silent --prefix /tmp/pnpm "pnpm@$PNPM" >/dev/null
    PNPM_BIN=/tmp/pnpm/node_modules/.bin/pnpm
    $PNPM_BIN install --frozen-lockfile --filter "@plimail/push-relay..." >/dev/null
    cd apps/push-relay
    eval "$BASELINE_CMD"
    echo "== Plimail cases on the Rust relay"
    $PNPM_BIN exec vitest run --config test-rust/vitest.config.ts
  '

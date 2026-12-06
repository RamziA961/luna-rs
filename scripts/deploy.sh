#!/usr/bin/env bash
# Deploys luna-rs to the Raspberry Pi.
#
#   scripts/deploy.sh             build, ship and restart the bot
#   scripts/deploy.sh --rollback  go back to the image before the last deploy
#
# The binary is cross-compiled here for arm64 (compiling on the Pi is slow), and
# the Pi wraps it in the runtime image (Dockerfile target `prebuilt`), so only
# the ~20 MB binary crosses the network. The Pi keeps its own Secrets.toml,
# which this script never reads or copies.
#
# Needs the tools in mise.toml (`mise install`), and SSH access to the Pi.
# Settings, from the environment or from a .env file in the project root (see
# .env.example):
#   DEPLOY_HOST  required, the SSH destination, e.g. user@raspberrypi.local
#   DEPLOY_DIR   default luna-rs (relative to the remote home directory)

set -euo pipefail

cd "$(dirname "$0")/.."

if [[ -f .env ]]; then
  set -a
  # shellcheck source=/dev/null
  . ./.env
  set +a
fi

HOST="${DEPLOY_HOST:-}"
DIR="${DEPLOY_DIR:-luna-rs}"
TARGET="aarch64-unknown-linux-musl"
# The Pi runs the metrics stack too, so include the exporter.
FEATURES="o11y"
COMPOSE="docker compose -f compose.prod.yaml -f compose.o11y.yaml"

step() { printf '\n\033[1m==> %s\033[0m\n' "$*"; }
die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
remote() { ssh -o BatchMode=yes -o ConnectTimeout=10 "$HOST" "$@"; }

[[ -n "$HOST" ]] || die "set DEPLOY_HOST, the Pi's SSH destination, in .env (see .env.example) or the environment"

# Waits for the restarted bot to stay up, and shows its first log lines.
check_running() {
  step "Checking the bot on $HOST"
  sleep 10
  remote "docker inspect -f '{{.State.Status}} (restarts: {{.RestartCount}})' luna-rs; docker logs --tail 5 luna-rs"
  local status
  status=$(remote "docker inspect -f '{{.State.Running}} {{.RestartCount}}' luna-rs")
  [[ "$status" == "true 0" ]] || die "the bot is not running cleanly ($status); see 'docker logs luna-rs' on the Pi, or run $0 --rollback"
}

if [[ "${1:-}" == "--rollback" ]]; then
  step "Rolling back to the previous image on $HOST"
  remote "docker image inspect luna-rs:previous >/dev/null 2>&1" \
    || die "no luna-rs:previous image on $HOST to roll back to"
  remote "cd $DIR && docker tag luna-rs:previous luna-rs:latest && $COMPOSE up -d luna-rs"
  check_running
  exit 0
elif [[ $# -gt 0 ]]; then
  die "unknown argument: $1 (usage: $0 [--rollback])"
fi

step "Checking $HOST"
remote "test -f $DIR/Secrets.toml" \
  || die "$HOST:$DIR/Secrets.toml is missing; create it on the Pi from Secrets.example.toml first"

commit=$(git rev-parse --short HEAD)
if [[ -n "$(git status --porcelain)" ]]; then
  commit="$commit-dirty"
  echo "Note: deploying uncommitted changes."
fi

step "Cross-compiling $commit for $TARGET"
cargo zigbuild --release --features "$FEATURES" --target "$TARGET"

step "Copying the binary and compose files to $HOST:$DIR"
remote "mkdir -p $DIR/build"
rsync -az --info=stats1 \
  Dockerfile compose.prod.yaml compose.o11y.yaml o11y "$HOST:$DIR/"
rsync -az --info=stats1 "target/$TARGET/release/luna-rs" "$HOST:$DIR/build/luna-rs"

step "Building the image on $HOST"
# Keep the running image as luna-rs:previous, for --rollback.
remote "cd $DIR \
  && if docker image inspect luna-rs:latest >/dev/null 2>&1; then docker tag luna-rs:latest luna-rs:previous; fi \
  && docker build --target prebuilt -f Dockerfile \
       --label org.opencontainers.image.revision=$commit \
       -t luna-rs:latest build"

step "Restarting the bot"
remote "cd $DIR && $COMPOSE up -d && docker image prune -f >/dev/null"

check_running
step "Deployed $commit to $HOST"

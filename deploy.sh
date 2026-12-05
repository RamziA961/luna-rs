#!/usr/bin/env bash
# Build the luna-rs image locally and deploy it to a remote Docker host over SSH.

set -euo pipefail

PI_HOST="${PI_HOST:-ramzi@pi.local}"
REMOTE_DIR="${REMOTE_DIR:-luna-rs}"
IMAGE="luna-rs:latest"

usage() {
  cat <<EOF
Usage: ./deploy.sh [--dry-run] [--skip-build] [--no-o11y]

Options:
  --dry-run     Print the commands without running them
  --skip-build  Deploy the existing $IMAGE instead of rebuilding it
  --no-o11y     Build without metrics and skip the Prometheus/Grafana stack

Environment:
  PI_HOST       SSH destination (default: ramzi@pi.local)
  REMOTE_DIR    Deploy directory on the host, relative to its home (default: luna-rs)
EOF
}

dry_run=false
skip_build=false
o11y=true

for arg in "$@"; do
  case "$arg" in
    --dry-run) dry_run=true ;;
    --skip-build) skip_build=true ;;
    --no-o11y) o11y=false ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      usage >&2
      exit 1
      ;;
  esac
done

# Runs a shell command string, or just prints it with --dry-run.
run() {
  echo "+ $1"
  if [ "$dry_run" = false ]; then
    bash -c "$1"
  fi
}

step() {
  echo "==> $1"
}

cd "$(dirname "$0")"

if [ ! -f Secrets.toml ]; then
  echo "Secrets.toml not found, see README.md#configuration" >&2
  exit 1
fi

compose_files="-f compose.prod.yaml"
sync_files="compose.prod.yaml Secrets.toml"
features=""
if [ "$o11y" = true ]; then
  compose_files+=" -f compose.o11y.yaml"
  sync_files+=" compose.o11y.yaml o11y"
  features="o11y"
fi

step "Checking Docker on $PI_HOST"
run "ssh -o ConnectTimeout=10 $PI_HOST 'docker info >/dev/null'"

if [ "$skip_build" = false ]; then
  step "Building $IMAGE for linux/arm64"
  run "docker build --platform linux/arm64 --build-arg BUILD_PROFILE=release --build-arg FEATURES=$features -t $IMAGE ."
fi

step "Sending $IMAGE to $PI_HOST"
run "docker save $IMAGE | gzip | ssh $PI_HOST 'gunzip | docker load'"

step "Syncing config to $PI_HOST:$REMOTE_DIR"
run "ssh $PI_HOST 'mkdir -p $REMOTE_DIR'"
run "rsync -a --delete-after $sync_files $PI_HOST:$REMOTE_DIR/"

step "Starting services"
run "ssh $PI_HOST 'cd $REMOTE_DIR && docker compose $compose_files up -d --remove-orphans && docker image prune -f'"

step "Deployed to $PI_HOST"

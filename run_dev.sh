#!/usr/bin/env bash
set -Eeuo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

die() {
  echo "run_dev.sh: $*" >&2
  exit 1
}

load_env() {
  local file="$1"
  [[ -f "$file" ]] || return 0
  set -a
  # shellcheck disable=SC1090
  source "$file"
  set +a
  local assignment
  while IFS= read -r assignment; do
    export "$assignment"
  done < "$ORIGINAL_ENV_FILE"
}

lmstudio_chat_url() {
  local url="${1%/}"
  if [[ "$url" == */chat/completions ]]; then
    printf '%s' "$url"
  elif [[ "$url" == */v1 ]]; then
    printf '%s/chat/completions' "$url"
  else
    printf '%s/v1/chat/completions' "$url"
  fi
}

lmstudio_models_url() {
  local url="${1%/}"
  url="${url%/chat/completions}"
  url="${url%/models}"
  url="${url%/}"
  if [[ "$url" != */v1 ]]; then
    url="${url}/v1"
  fi
  printf '%s/models' "$url"
}

port_in_use() {
  lsof -n -P -iTCP:"$1" -sTCP:LISTEN >/dev/null 2>&1
}

pids_for_port() {
  lsof -tiTCP:"$1" -sTCP:LISTEN 2>/dev/null || true
}

child_pids() {
  pgrep -P "$1" 2>/dev/null || true
}

kill_tree() {
  local pid="$1"
  local signal="${2:-TERM}"
  local child
  [[ -n "$pid" ]] || return 0
  kill -0 "$pid" 2>/dev/null || return 0
  for child in $(child_pids "$pid"); do
    kill_tree "$child" "$signal"
  done
  kill "-$signal" "$pid" 2>/dev/null || true
}

wait_for_exit() {
  local pid="$1"
  local i
  [[ -n "$pid" ]] || return 0
  for i in $(seq 1 20); do
    kill -0 "$pid" 2>/dev/null || return 0
    sleep 0.1
  done
  return 1
}

wait_for_port_free() {
  local port="$1"
  local i
  for i in $(seq 1 30); do
    port_in_use "$port" || return 0
    sleep 0.1
  done
  return 1
}

free_port() {
  local port="$1"
  local label="$2"
  local pids pid
  pids="$(pids_for_port "$port")"
  [[ -n "$pids" ]] || return 0
  echo "run_dev.sh: killing existing $label listener(s) on port $port: $pids" >&2
  for pid in $pids; do
    kill_tree "$pid" TERM
  done
  if ! wait_for_port_free "$port"; then
    for pid in $pids; do
      kill_tree "$pid" KILL
    done
  fi
  wait_for_port_free "$port" || die "port $port is still busy after killing existing $label listener(s)"
}

ORIGINAL_ENV_FILE="$(mktemp)"
while IFS= read -r key; do
  printf '%s=%s\n' "$key" "$(printenv "$key")" >> "$ORIGINAL_ENV_FILE"
done < <(compgen -e)
trap 'rm -f "$ORIGINAL_ENV_FILE"' EXIT

load_env "$ROOT/backend/.env"
load_env "$ROOT/.env"

if [[ $# -gt 0 && -n "${1:-}" ]]; then
  export ATLAS_LLM_PROVIDER="$1"
fi

if [[ $# -gt 1 && -n "${2:-}" ]]; then
  export ATLAS_LLM_PRIMARY="$2"
fi

if [[ -z "${ATLAS_LLM_PROVIDER:-}" ]]; then
  if [[ -n "${CEREBRAS_API_KEY:-}" ]]; then
    export ATLAS_LLM_PROVIDER="parallel"
  else
    export ATLAS_LLM_PROVIDER="lmstudio"
  fi
fi

export ATLAS_LLM_PRIMARY="${ATLAS_LLM_PRIMARY:-cerebras}"
export LMSTUDIO_MODEL="${LMSTUDIO_MODEL:-gemma-4-31b-it-mlx}"
export LMSTUDIO_BASE_URL="${LMSTUDIO_BASE_URL:-${LM_STUDIO_BASE_URL:-http://localhost:1234/v1}}"
if [[ -z "${LMSTUDIO_URL:-}" ]]; then
  export LMSTUDIO_URL="$(lmstudio_chat_url "$LMSTUDIO_BASE_URL")"
fi
export ATLAS_DIR="${ATLAS_DIR:-atlas}"
export RUST_LOG="${RUST_LOG:-info,atlas_backend=info}"

BACKEND_HOST="${BACKEND_HOST:-127.0.0.1}"
BACKEND_PORT="${BACKEND_PORT:-${PORT:-8000}}"
FRONTEND_HOST="${VITE_HOST:-127.0.0.1}"
FRONTEND_PORT="${FRONTEND_PORT:-${VITE_PORT:-5173}}"

requested_backend_port="$BACKEND_PORT"
requested_frontend_port="$FRONTEND_PORT"

cleanup_backend_ports="${ATLAS_BACKEND_PORT_CLEANUP:-8001 8002}"
cleanup_frontend_ports="${ATLAS_FRONTEND_PORT_CLEANUP:-5173 5174}"
for cleanup_port in $requested_backend_port $cleanup_backend_ports; do
  free_port "$cleanup_port" "backend"
done
for cleanup_port in $requested_frontend_port $cleanup_frontend_ports; do
  free_port "$cleanup_port" "frontend"
done

export PORT="$BACKEND_PORT"
export BACKEND_PORT
export VITE_HOST="$FRONTEND_HOST"
export VITE_PORT="$FRONTEND_PORT"
export VITE_BACKEND_URL="http://${BACKEND_HOST}:${BACKEND_PORT}"
export CARGO_CACHE_AUTO_CLEAN_FREQUENCY="${CARGO_CACHE_AUTO_CLEAN_FREQUENCY:-never}"

mode="$(printf '%s' "$ATLAS_LLM_PROVIDER" | tr '[:upper:]' '[:lower:]')"
case "$mode" in
  cerebras)
    [[ -n "${CEREBRAS_API_KEY:-}" ]] || die "CEREBRAS_API_KEY is required for ATLAS_LLM_PROVIDER=cerebras"
    ;;
  parallel|both|dual)
    [[ -n "${CEREBRAS_API_KEY:-}" ]] || die "CEREBRAS_API_KEY is required for ATLAS_LLM_PROVIDER=$ATLAS_LLM_PROVIDER"
    ;;
  lmstudio|lm-studio|local)
    ;;
  *)
    die "ATLAS_LLM_PROVIDER must be cerebras, lmstudio, or parallel"
    ;;
esac

command -v cargo >/dev/null || die "cargo not found"
command -v npm >/dev/null || die "npm not found"
command -v curl >/dev/null || die "curl not found"

if [[ ! -x "$ROOT/react_app/node_modules/.bin/vite" ]]; then
  (cd "$ROOT/react_app" && npm ci)
fi

if [[ "$mode" == "lmstudio" || "$mode" == "lm-studio" || "$mode" == "local" || "$mode" == "parallel" || "$mode" == "both" || "$mode" == "dual" ]]; then
  models_url="${LMSTUDIO_MODELS_URL:-$(lmstudio_models_url "${LMSTUDIO_URL:-$LMSTUDIO_BASE_URL}")}"
  if ! curl -fsS --max-time 2 "$models_url" >/dev/null 2>&1; then
    echo "run_dev.sh: warning: LM Studio did not answer at $models_url" >&2
    echo "run_dev.sh: start LM Studio server with model $LMSTUDIO_MODEL for local-provider calls" >&2
  fi
fi

backend_pid=""
frontend_pid=""

cleanup() {
  local exit_code=$?
  trap - EXIT INT TERM
  rm -f "$ORIGINAL_ENV_FILE"
  [[ -n "$frontend_pid" ]] && kill_tree "$frontend_pid" TERM
  [[ -n "$backend_pid" ]] && kill_tree "$backend_pid" TERM
  wait_for_exit "$frontend_pid" || kill_tree "$frontend_pid" KILL
  wait_for_exit "$backend_pid" || kill_tree "$backend_pid" KILL
  exit "$exit_code"
}

trap cleanup EXIT INT TERM

(cd "$ROOT" && exec cargo run --manifest-path backend/Cargo.toml) &
backend_pid="$!"

backend_url="http://${BACKEND_HOST}:${BACKEND_PORT}"
until curl -fs --max-time 1 "$backend_url/healthz" >/dev/null 2>&1; do
  kill -0 "$backend_pid" 2>/dev/null || die "backend exited before /healthz became available"
  sleep 0.5
done

(
  cd "$ROOT/react_app"
  unset CEREBRAS_API_KEY NASA_KEY LMSTUDIO_API_KEY LM_STUDIO_API_KEY
  exec ./node_modules/.bin/vite --host "$FRONTEND_HOST" --port "$FRONTEND_PORT" --strictPort
) &
frontend_pid="$!"

frontend_url="http://${FRONTEND_HOST}:${FRONTEND_PORT}"
until curl -fs --max-time 1 "$frontend_url" >/dev/null 2>&1; do
  kill -0 "$frontend_pid" 2>/dev/null || die "frontend exited before Vite became available"
  sleep 0.5
done

echo "Backend:  $backend_url"
echo "Frontend: $frontend_url"
echo "Domain:   atlasenergy.com"
echo "LLM:      $ATLAS_LLM_PROVIDER primary=$ATLAS_LLM_PRIMARY"

while kill -0 "$backend_pid" 2>/dev/null && kill -0 "$frontend_pid" 2>/dev/null; do
  sleep 1
done

die "one dev process exited"

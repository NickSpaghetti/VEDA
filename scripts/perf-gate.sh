#!/usr/bin/env bash
# Constrained production container performance and resource gate for veda-web.
#
# Asserts:
#   - Runs cleanly under `--memory=64m --memory-swap=64m --cpus=0.5`
#   - Peak resident memory (`VmHWM`) <= 48 MB (49152 kB)
#   - `oha` p95 latency < 50 ms on `/sessions/1/series`
#   - Idle CPU ~0%

set -euo pipefail

IMAGE="${VEDA_PROD_IMAGE:-ghcr.io/nickspaghetti/veda:local}"
PORT="${VEDA_PERF_PORT:-18081}"
DATA_DIR="$(mktemp -d /tmp/veda-perf-XXXXXX)"
CID=""

cleanup() {
  if [ -n "$CID" ]; then
    docker stop "$CID" >/dev/null 2>&1 || true
  fi
  rm -rf "$DATA_DIR"
}
trap cleanup EXIT

mkdir -p "$DATA_DIR/blobs"
touch "$DATA_DIR/veda.sqlite"
chmod -R a+rwX "$DATA_DIR"

echo "[perf-gate] Running SQLite migrations in prod image ($IMAGE)..."
docker run --rm \
  --user "$(id -u):$(id -g)" \
  --memory=64m --memory-swap=64m --cpus=0.5 \
  -v "$DATA_DIR:/data" \
  -e APP_ENV=local \
  -e DB_CONNECTION=sqlite \
  -e DATABASE_URL=sqlite:///data/veda.sqlite \
  -e VEDA_BLOB_DIR=/data/blobs \
  "$IMAGE" migrate --force

echo "[perf-gate] Starting constrained prod container (--memory=64m --cpus=0.5)..."
CID=$(docker run -d --rm \
  --user "$(id -u):$(id -g)" \
  --memory=64m --memory-swap=64m --cpus=0.5 \
  -p "127.0.0.1:${PORT}:8000" \
  -v "$DATA_DIR:/data" \
  -e APP_ENV=local \
  -e APP_KEY=base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA= \
  -e SESSION_DRIVER=memory \
  -e CACHE_STORE=memory \
  -e DB_CONNECTION=sqlite \
  -e DATABASE_URL=sqlite:///data/veda.sqlite \
  -e VEDA_BLOB_DIR=/data/blobs \
  "$IMAGE" serve --host 0.0.0.0 --port 8000)

for _ in $(seq 1 40); do
  if curl -fsS "http://127.0.0.1:${PORT}/health" >/dev/null 2>&1; then
    break
  fi
  sleep 0.25
done
curl -fsS "http://127.0.0.1:${PORT}/health" >/dev/null

echo "[perf-gate] Ingesting fixtures/sample_lsx9.tc..."
INGEST_JSON=$(curl -fsS -X POST "http://127.0.0.1:${PORT}/api/v1/sessions" \
  -F "title=Perf Gate Fixture" \
  -F "recording=@fixtures/sample_lsx9.tc;filename=sample_lsx9.tc")
SESSION_ID=$(printf '%s' "$INGEST_JSON" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')

# Warm up SQLite pool and OS page cache before measuring steady-state latency.
for _ in $(seq 1 5); do
  curl -fsS "http://127.0.0.1:${PORT}/sessions/${SESSION_ID}/series" >/dev/null
done

echo "[perf-gate] Benchmarking /sessions/${SESSION_ID}/series with oha (200 reqs, c=4)..."
OHA_JSON=$(docker run --rm --network host "${OHA_IMAGE:-ghcr.io/hatoo/oha@sha256:9e8cd7468794d692acda410de42738aa1d2fa0268a5c56d1d58581874ee2b0eb}" \
  -n 200 -c 4 --no-tui --output-format json \
  "http://127.0.0.1:${PORT}/sessions/${SESSION_ID}/series")

P95_SEC=$(printf '%s' "$OHA_JSON" | python3 -c 'import json,sys; d=json.load(sys.stdin); print(d["latencyPercentiles"]["p95"])')
P95_MS=$(python3 -c "print(f'{float(${P95_SEC})*1000:.2f}')")
echo "[perf-gate] oha p95 latency: ${P95_MS} ms (budget: < 50.00 ms)"
python3 -c "import sys; sys.exit(0 if float('${P95_MS}') < 50.0 else 1)" || {
  echo "FAIL: p95 latency ${P95_MS} ms exceeded 50 ms budget" >&2
  exit 1
}

VMHWM_KB=$(docker exec "$CID" awk '/^VmHWM:/ {print $2}' /proc/1/status)
VMHWM_MB=$(python3 -c "print(f'{int(${VMHWM_KB})/1024:.2f}')")
echo "[perf-gate] Peak VmHWM: ${VMHWM_MB} MB (${VMHWM_KB} kB, budget: <= 48.00 MB)"
if [ "$VMHWM_KB" -gt 49152 ]; then
  echo "FAIL: VmHWM ${VMHWM_KB} kB exceeded 49152 kB (48 MB) budget" >&2
  exit 1
fi

sleep 2
IDLE_CPU=$(docker stats --no-stream --format '{{.CPUPerc}}' "$CID" | tr -d '%')
echo "[perf-gate] Idle CPU: ${IDLE_CPU}%"
python3 -c "import sys; sys.exit(0 if float('${IDLE_CPU}') < 2.0 else 1)" || {
  echo "FAIL: idle CPU ${IDLE_CPU}% exceeded 2.0% threshold" >&2
  exit 1
}

echo "[perf-gate] PASS: VmHWM=${VMHWM_MB} MB, p95=${P95_MS} ms, idle CPU=${IDLE_CPU}%"

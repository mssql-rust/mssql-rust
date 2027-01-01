#!/usr/bin/env bash
#
# Start a SQL Server for the test suite, with podman or docker.
#
#   ./docker/test-server.sh up      # build, start, wait until it accepts connections
#   ./docker/test-server.sh down    # stop and remove
#
# A server that stops by itself, or with the machine, stays until `down`, so
# its log can still be read.
#   ./docker/test-server.sh logs    # follow the server log
#
# Then:
#
#   export MSSQL_TEST_CONNECTION_STRING='server=tcp:localhost,1433;user=SA;password=<YourStrong@Passw0rd>;TrustServerCertificate=true'
#   cargo test
#
# IMAGE selects the flavour (a docker/docker-$IMAGE.dockerfile); the
# default works on both x86_64 and arm64. The full SQL Server images
# (mssql-2017 to mssql-2025) are x86_64 only, so they are built and run as
# linux/amd64. On Apple silicon, enable Rosetta in the Podman machine
# (`podman machine init --rosetta`) or Docker Desktop: SQL Server crashes
# under QEMU. NAME and PORT let one run beside another server, e.g.
#
#   IMAGE=mssql-2025 NAME=mssql-test-2025 PORT=1435 ./docker/test-server.sh up

set -euo pipefail

IMAGE_SET="${IMAGE+1}"
PORT_SET="${PORT+1}"

ENGINE="${ENGINE:-$(command -v podman >/dev/null 2>&1 && echo podman || echo docker)}"
NAME="${NAME:-mssql-test-mssql}"
PORT="${PORT:-1433}"
IMAGE="${IMAGE:-azure-sql-edge}"
PASSWORD='<YourStrong@Passw0rd>'
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
case "$IMAGE" in
  mssql-*) PLATFORM=(--platform linux/amd64) ;;
  *) PLATFORM=() ;;
esac

inspect_container() {
  "$ENGINE" container inspect \
    --format '{{index .Config.Labels "io.mssql-rust.test-server"}}|{{index .Config.Labels "io.mssql-rust.image"}}|{{index .Config.Labels "io.mssql-rust.port"}}|{{.State.Running}}|{{.Id}}' \
    "$NAME" 2>/dev/null
}

cleanup_startup() {
  # Only this run can have created this ID. A name collision, even after
  # inspection, must never cause us to remove somebody else's server.
  if [ "$?" -ne 0 ] && [ -s "$cidfile" ]; then
    "$ENGINE" rm -f -v "$(cat "$cidfile")" >/dev/null || true
  fi
  rm -f "$cidfile"
  rmdir "$startup_dir"
}

wait_until_ready() {
  local id="$1" probe
  probe="$(cat "$HERE/check-login.sh")"
  # The port opens well before the server will answer, so poll the log
  # rather than the socket.
  #
  # The log is captured into a variable and matched there, rather than
  # piped into `grep -q`. Under `set -o pipefail`, `grep -q` exits on the
  # first match, the writer upstream dies of SIGPIPE, and the pipeline
  # reports failure even though the match succeeded — so the wait never
  # ends.
  echo -n "waiting for SQL Server"
  for _ in $(seq 1 120); do
    logs="$("$ENGINE" logs "$id" 2>&1 || true)"

    case "$logs" in
      *"SQL Server is now ready for client connections"*)
        if "$ENGINE" exec "$id" sh -c "$probe"; then
          echo " — ready"
          exit 0
        fi
        ;;
    esac

    running="$("$ENGINE" container inspect --format '{{.State.Running}}' "$id" 2>/dev/null || true)"
    case "$running" in
      true) ;;
      *)
        echo " — container exited:"
        "$ENGINE" logs --tail 30 "$id" || true
        exit 1
        ;;
    esac

    echo -n .
    sleep 2
  done
  echo " — gave up; last lines:"
  "$ENGINE" logs --tail 30 "$id"
  exit 1
}

case "${1:-up}" in
  up)
    if existing="$(inspect_container)"; then
      IFS='|' read -r owned existing_image existing_port is_running id <<<"$existing"
      if [ "$owned" != "true" ]; then
        echo "error: container '$NAME' already exists and is not owned by test-server.sh (SS25-5); set NAME and PORT to run beside it" >&2
        exit 1
      fi
      if [ "$existing_image" != "$IMAGE" ] || [ "$existing_port" != "$PORT" ]; then
        echo "error: owned test-server container '$NAME' uses image '$existing_image' on port '$existing_port', not '$IMAGE' on port '$PORT'" >&2
        exit 1
      fi
      if [ "$is_running" != "true" ]; then
        echo "error: owned test-server container '$NAME' exists but is stopped; run '$0 down' first or pick another NAME" >&2
        exit 1
      fi
      # Older fixtures may expose the test login beyond this host.
      if [ "$("$ENGINE" port "$id" 1433/tcp)" != "127.0.0.1:$PORT" ]; then
        echo "error: refusing to reuse '$NAME' without an exclusive loopback binding. Pick another NAME and PORT." >&2
        exit 1
      fi
      echo "reusing healthy test-server container '$NAME' (engine: $ENGINE   image: $IMAGE   port: $PORT)"
      wait_until_ready "$id"
    fi
    echo "engine: $ENGINE   image: $IMAGE   port: $PORT"
    "$ENGINE" build -q ${PLATFORM[@]+"${PLATFORM[@]}"} -f "$HERE/docker-$IMAGE.dockerfile" -t "$NAME:local" "$HERE"
    startup_dir="$(mktemp -d "${TMPDIR:-/tmp}/mssql-start.XXXXXXXX")"
    cidfile="$startup_dir/cid"
    trap cleanup_startup EXIT
    trap 'exit 1' HUP INT TERM
    # No --rm: the engine would delete a crashed server's log before
    # wait_until_ready prints it. cleanup_startup removes a failed start.
    "$ENGINE" run -d --cidfile "$cidfile" ${PLATFORM[@]+"${PLATFORM[@]}"} --name "$NAME" \
      --label io.mssql-rust.test-server=true \
      --label "io.mssql-rust.image=$IMAGE" \
      --label "io.mssql-rust.port=$PORT" \
      -e ACCEPT_EULA=Y \
      -e "MSSQL_SA_PASSWORD=$PASSWORD" \
      -e "SA_PASSWORD=$PASSWORD" \
      -p "127.0.0.1:$PORT:1433" \
      "$NAME:local" >/dev/null
    wait_until_ready "$(cat "$cidfile")"
    ;;
  down)
    if ! existing="$(inspect_container)"; then
      echo "$NAME is not running"
      exit 0
    fi
    IFS='|' read -r owned existing_image existing_port _is_running id <<<"$existing"
    if [ "$owned" != "true" ]; then
      echo "error: refusing to remove '$NAME' because it is not owned by test-server.sh (SS25-5)" >&2
      exit 1
    fi
    if { [ -n "$IMAGE_SET" ] && [ "$existing_image" != "$IMAGE" ]; } || { [ -n "$PORT_SET" ] && [ "$existing_port" != "$PORT" ]; }; then
      echo "error: refusing to remove owned test-server container '$NAME' (image '$existing_image', port '$existing_port' does not match requested '$IMAGE' / '$PORT')" >&2
      exit 1
    fi
    "$ENGINE" rm -f -v "$id" >/dev/null
    echo "removed $NAME"
    ;;
  logs)
    "$ENGINE" logs -f "$NAME"
    ;;
  *)
    echo "usage: $0 {up|down|logs}" >&2
    exit 2
    ;;
esac

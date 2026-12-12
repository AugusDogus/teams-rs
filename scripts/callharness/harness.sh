#!/usr/bin/env bash
# The call harness: the official web client, one headless browser a test
# account, in a container on the build server (.remote-build.env), driven
# with agent-browser and recorded by record.mjs. See README.md here.
#   harness.sh build                 sync these scripts there and build the image
#   harness.sh start | stop          the container (profiles and captures persist)
#   harness.sh sh <script>           run a local script file inside the container
#   harness.sh run <script> [args]   run one of these scripts inside the container
#   harness.sh fill <session> <field> <button> <secret file>
#                                    type a secret into a field and press a button
#   harness.sh native <account> [place] [NAME=value ...]
#                                    our client as that account: call-probe answer (or place),
#                                    in the build image, on the account's own session
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
. "$HERE/../../.remote-build.env"
HOST="${TEAMS_BUILD_HOST:?set TEAMS_BUILD_HOST in .remote-build.env}"
DIR="${TEAMS_HARNESS_DIR:-$(dirname "${TEAMS_BUILD_DIR:?set TEAMS_BUILD_DIR}")/teams-harness}"
case "${1:-}" in
  build)
    ssh "$HOST" "mkdir -p '$DIR/work' '$DIR/state' && chmod 700 '$DIR/state'"
    rsync -az --delete --exclude harness.sh --exclude README.md "$HERE/" "$HOST:$DIR/work/"
    ssh "$HOST" "cd '$DIR/work' && docker build -q -t teams-harness . >/dev/null && echo built teams-harness"
    ;;
  start)
    # The host's network: a call's media reaches a browser as it reaches any
    # program there. State is the accounts' sign-ins: profiles, captures.
    ssh "$HOST" "docker rm -f teams-harness >/dev/null 2>&1; docker run -d --name teams-harness --network host --shm-size=2g \
      -v '$DIR/state':/state -v '$DIR/work':/harness teams-harness sleep infinity >/dev/null && echo started"
    ;;
  stop)
    ssh "$HOST" "docker rm -f teams-harness >/dev/null 2>&1; echo stopped"
    ;;
  sh)
    exec ssh "$HOST" docker exec -i teams-harness bash -s < "${2:?a script file}"
    ;;
  run)
    SCRIPT="${2:?a script of this directory}"; shift 2
    exec ssh "$HOST" docker exec -i -e "HARNESS_DOMAIN=${HARNESS_DOMAIN:-}" teams-harness "/harness/$SCRIPT" "$@"
    ;;
  fill)
    # Over ssh's standard input: never a command line, never a file there.
    python3 -I -c 'import json,sys; v=open(sys.argv[3]).read().rstrip("\r\n"); print(json.dumps([["fill",sys.argv[1],v],["click",sys.argv[2]]]))' "$3" "$4" "$5" \
      | ssh "$HOST" docker exec -i teams-harness agent-browser --session "$2" batch --json --omit-command 2>&1 \
      | python3 -I -c 'import json,sys; print([(r.get("success"), (r.get("error") or "")[:80]) for r in json.load(sys.stdin)])'
    ;;
  native)
    # The probe the last remote build left (scripts/remote-build.sh --bin
    # call-probe), run where it was built, with the account's directory
    # (native-session.sh wrote its session there) as its config, data and
    # cache: nothing of anyone's real account is in reach.
    ACCOUNT="${2:?an account}"; shift 2
    # (`place` before the settings calls someone; else it waits for a ring.)
    # (`join <thread or meeting link>` joins a call already running there,
    # as a meeting is joined.)
    MODE=answer
    if [ "${1:-}" = place ] || [ "${1:-}" = answer ]; then MODE="$1"; shift; fi
    if [ "${1:-}" = join ]; then MODE="'${2:?join: a thread id or a meeting link}'"; shift 2; fi
    IMAGE="teams-build:$(sha256sum "$HERE/../remote-build.Dockerfile" | cut -c1-12)"
    ENVS=()
    for pair in "$@"; do ENVS+=(-e "$pair"); done
    exec ssh "$HOST" docker run --rm --name "teams-native-$ACCOUNT" --network host \
      -v "'$TEAMS_BUILD_DIR/target/debug':/probe:ro" -v "'$DIR/state/native/$ACCOUNT':/account" \
      -e HOME=/account/home -e XDG_CONFIG_HOME=/account/config -e XDG_DATA_HOME=/account/data -e XDG_CACHE_HOME=/account/cache \
      -e LD_LIBRARY_PATH=/probe -e RUST_LOG="${RUST_LOG:-warn}" "${ENVS[@]}" "$IMAGE" /probe/call-probe "$MODE"
    ;;
  *)
    sed -n '2,15p' "$0" >&2; exit 2
    ;;
esac

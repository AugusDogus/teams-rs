#!/usr/bin/env bash
# The call harness: the official web client, one headless browser a test
# account, in a container on the build server (.remote-build.env), driven
# with agent-browser and recorded by record.mjs. See README.md here.
#   harness.sh build                 sync these scripts there and build the image
#   harness.sh start | stop          the container (profiles and captures persist)
#   harness.sh sh <script>           run a local script file inside the container
#   harness.sh fill <session> <field> <button> <secret file>
#                                    type a secret into a field and press a button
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
  fill)
    # Over ssh's standard input: never a command line, never a file there.
    python3 -I -c 'import json,sys; v=open(sys.argv[3]).read().rstrip("\r\n"); print(json.dumps([["fill",sys.argv[1],v],["click",sys.argv[2]]]))' "$3" "$4" "$5" \
      | ssh "$HOST" docker exec -i teams-harness agent-browser --session "$2" batch --json --omit-command 2>&1 \
      | python3 -I -c 'import json,sys; print([(r.get("success"), (r.get("error") or "")[:80]) for r in json.load(sys.stdin)])'
    ;;
  *)
    sed -n '2,11p' "$0" >&2; exit 2
    ;;
esac

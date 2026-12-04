#!/usr/bin/env bash
# A session for our own client as a test account, made from the account's
# browser here: the web client's refresh token for the client id ours signs
# in with, written as the session.json our client reads, under
# /state/native/<account>/config/teams-client (the account's own
# XDG_CONFIG_HOME, nobody's real one). The token goes from the page to the
# file and is never printed. The web client's token lasts a day, so this is
# run before a scenario, with the account's browser up and Teams loaded.
#   native-session.sh <account>        write the session, print whose it is
#   native-session.sh <account> --id   print the account's object id only
set -euo pipefail
NAME="$1"; ONLY_ID="${2:-}"
CLIENT_ID="5e3ce6c0-2b1f-4285-8d4b-75ee78787346"   # teams_core::consts::CLIENT_ID
OUT="/state/native/$NAME/config/teams-client"
agent-browser --session "$NAME" eval "(() => {
  const keys = Object.keys(localStorage);
  const read = k => { try { return JSON.parse(localStorage.getItem(k)); } catch (e) { return null; } };
  const token = keys.filter(k => k.includes('|refreshtoken|')).map(read).find(v => v && v.clientId === '$CLIENT_ID' && v.secret);
  if (!token) return JSON.stringify({error: 'no refresh token for our client id in this profile: is Teams loaded and signed in?'});
  const [oid, tid] = token.homeAccountId.split('.');
  const account = keys.map(read).find(v => v && v.homeAccountId === token.homeAccountId && v.username);
  return JSON.stringify({refresh_token: token.secret, tenant_id: tid, user_id: oid, display_name: account ? (account.name || account.username) : null});
})()" | python3 -I -c '
import json, os, sys
out, only_id = sys.argv[1], sys.argv[2] == "--id"
got = json.loads(sys.stdin.read())
if isinstance(got, str):
    got = json.loads(got)
if "error" in got:
    sys.exit(got["error"])
if only_id:
    print(got["user_id"])
    sys.exit(0)
os.makedirs(out, mode=0o700, exist_ok=True)
path = os.path.join(out, "session.json")
with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "w") as f:
    json.dump(got, f)
print("session for %s (%s) written, token of %d characters" % (got["display_name"], got["user_id"], len(got["refresh_token"])))
' "$OUT" "$ONLY_ID"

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
agent-browser --session "$NAME" eval "(async () => {
  // An entry as the web client's sign-in library keeps it: plain, or (its
  // newer versions) encrypted under a key the same profile holds in the
  // cookie msal.cache.encryption: AES-GCM with a key derived by HKDF
  // (SHA-256) from that base key, the entry's nonce as salt and the client
  // id as context (msal-browser's BrowserCrypto.decrypt).
  const bytes = t => Uint8Array.from(atob(t.replace(/-/g, '+').replace(/_/g, '/').padEnd(Math.ceil(t.length / 4) * 4, '=')), c => c.charCodeAt(0));
  const cookie = document.cookie.split(';').map(c => c.trim()).find(c => c.startsWith('msal.cache.encryption='));
  let base = null;
  if (cookie) { try { base = await crypto.subtle.importKey('raw', bytes(JSON.parse(decodeURIComponent(cookie.slice(cookie.indexOf('=') + 1))).key), 'HKDF', false, ['deriveKey']); } catch (e) {} }
  const read = async k => {
    let v; try { v = JSON.parse(localStorage.getItem(k)); } catch (e) { return null; }
    if (!v || !v.nonce || !v.data) return v;
    if (!base) return null;
    try {
      const key = await crypto.subtle.deriveKey({name: 'HKDF', salt: bytes(v.nonce), hash: 'SHA-256', info: new TextEncoder().encode(k.includes('$CLIENT_ID') ? '$CLIENT_ID' : '')}, base, {name: 'AES-GCM', length: 256}, false, ['decrypt']);
      return JSON.parse(new TextDecoder().decode(await crypto.subtle.decrypt({name: 'AES-GCM', iv: new Uint8Array(12)}, key, bytes(v.data))));
    } catch (e) { return null; }
  };
  const keys = Object.keys(localStorage);
  let token = null;
  for (const k of keys.filter(k => k.includes('|refreshtoken|'))) { const v = await read(k); if (v && v.clientId === '$CLIENT_ID' && v.secret) { token = v; break; } }
  if (!token) return JSON.stringify({error: 'no readable refresh token for our client id in this profile: is Teams loaded and signed in?'});
  const [oid, tid] = token.homeAccountId.split('.');
  let account = null;
  for (const k of keys.filter(k => k.includes(token.homeAccountId) && !k.includes('token|'))) { const v = await read(k); if (v && v.homeAccountId === token.homeAccountId && v.username) { account = v; break; } }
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

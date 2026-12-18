# Microsoft Teams (new, `teams.cloud.microsoft`) API notes

Derived from an authenticated HAR capture. Single-tenant personal use.

## Auth (MSAL PKCE, refresh-token is the master key)

- Public client id: `5e3ce6c0-2b1f-4285-8d4b-75ee78787346` (Teams web / office hub)
- Redirect uri: `https://teams.cloud.microsoft/v2/authv2`
- Interactive login: `GET https://login.microsoftonline.com/{common|tenant}/oauth2/v2.0/authorize`
  with `response_type=code`, `code_challenge_method=S256`, `response_mode=fragment`.
- **Silent per-resource token** (what we replicate):
  `POST https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token`
  body (form-urlencoded):
  `grant_type=refresh_token`
  `client_id=5e3ce6c0-2b1f-4285-8d4b-75ee78787346`
  `scope=<resource>/.default openid profile offline_access`
  `refresh_token=<rt>`
  `client_info=1`
  Response: `access_token`, `refresh_token` (ROTATES — persist the new one), `expires_in`.

### Resources (audience) per endpoint prefix on `teams.cloud.microsoft`
| path prefix            | resource scope                                   |
|------------------------|--------------------------------------------------|
| `/api/chatsvc/amer`    | `https://ic3.teams.office.com/.default`          |
| `/api/csa/amer`        | `https://chatsvcagg.teams.microsoft.com/.default`|
| `/api/mt/amer`         | `https://api.spaces.skype.com/.default`          |
| `/ups/...` (presence)  | `https://presence.teams.microsoft.com/.default`  |

Auth header: `Authorization: Bearer <access_token>`.

### Getting the refresh token from the login webview
MSAL.js stores its cache in `localStorage`. After login, scan every localStorage
value; the refresh token entry is JSON with `"credentialType":"RefreshToken"` and
field `"secret"` = the refresh token. Also capture `"home_account_id"`/`realm`
(tenant id) from the account entry for the tenant-scoped token endpoint (or use
`common`).

## Submitting a Teams app for review

The desktop Apps page uses the [Microsoft Graph submission API](https://learn.microsoft.com/en-us/graph/api/teamsapp-publish?view=graph-rest-1.0).
It posts the original ZIP as `application/zip` to
`/v1.0/appCatalogs/teamsApps?requiresReview=true` with the signed-in user's
Graph token. The least privileged delegated permission is `AppCatalog.Submit`.
The client never omits the review flag, follows a redirect or retries the write.
A successful response must name the catalog entry and match the manifest ID
in `externalId`. A validation error can arrive in an HTTP 200 body.
Checked with a synthetic loopback catalog only. Tenant policies and grants
can prevent submission.

## Core chat endpoints (base `https://teams.cloud.microsoft`)

Region segment observed: `amer`. Common query header `behavioroverride: redirectAs404`.

- **Sidebar (chats + teams + channels)** — token: chatsvcagg
  `GET /api/csa/amer/api/v3/teams/users/me/updates?isPrefetch=false&enableMembershipSummary=true`
  → `{ chats:[], teams:[], channels:[], users:[], conversationFolders:{} }`
  chat item fields: `id`, `title`, `isRead`, `isOneOnOne`, `members`, `lastMessage{content,messageType,composeTime,imDisplayName}`, `chatType`.

- **Personal bot chats** (middle tier)
  `GET /api/mt/amer/beta/users/apps/entitlements` returns installed app definitions
  in the web client's personal app lookup. Match a 1:1 member's `28:<id>`
  to `bots[].id`, which can differ from the app ID. Use the app's `name`,
  `largeImageUrl` or `smallImageUrl` and the matching bot's `isNotificationOnly`.
  Only an explicit true flag disables replies. The parser follows the public
  web client and synthetic fixtures. Tenant responses remain unverified.

- **Messages in a conversation** — token: ic3
  `GET /api/chatsvc/amer/v1/users/ME/conversations/{convId}/messages?view=msnp24Equivalent|supportsMessageProperties&pageSize=200&startTime=1`
  (`convId` must be URL-encoded, e.g. `19%3A...%40thread.v2`)
  → `{ messages:[ {id, from, imdisplayname, content, messagetype, composetime, type, ...} ] }`
  `from` is a contacts URL ending in `8:orgid:<userId>`.

- **Jump to a chat message** (ic3)
  `GET /api/chatsvc/amer/v1/users/ME/conversations/{convId}/messages/epochTimeStamp/{messageId}?pageSize=42&direction=BIDIRECTIONAL&includeMetadata=true&locationType=Primary`
  The web client uses the numeric message ID as the timestamp. Check the
  returned IDs before navigating. The page includes neighbors and may
  supply a `_metadata.backwardLink` for history before it. Keep the newest
  page's delta cursor.

- **Send message** — token: ic3
  `POST /api/chatsvc/amer/v1/users/ME/conversations/{convId}/messages`
  body:
  ```json
  {"id":"-1","type":"Message","conversationid":"<convId>",
   "content":"<p>hello</p>","messagetype":"RichText/Html","contenttype":"Text",
   "clientmessageid":"<random int64>","imdisplayname":"<me>","from":"8:orgid:<myId>",
   "composetime":"<iso>","originalarrivaltime":"<iso>","properties":{}}
  ```
  → 201 `{ "OriginalArrivalTime": <ms> }`

- **Typing indicator**: same POST with `{"content":"","contenttype":"Application/Message","messagetype":"Control/Typing"}`

- **Thread/conversation metadata** — token: ic3
  `GET /api/chatsvc/amer/v1/threads?view=msnp24Equivalent&threadIds=<id>,<id>`

- **User profiles** — token: spaces
  `POST /api/mt/amer/beta/users/fetch` and `.../fetchShortProfile`
  Avatars: `GET /api/mt/amer/beta/users/{myId}/profilepicturev2/8:orgid:{otherId}`

## Identity constants from capture
- My user id (orgid): `4f49b3d7-33bf-411d-b945-3c521eb05b76`
- Tenant id: `260954b1-221d-4084-8d22-48012f167824`
(These are per-account and must be read from the id_token / profile at runtime, not hardcoded.)

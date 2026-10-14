# Meeting notes (the Notes tab)

A meeting's notes are a Loop page in the organizer's OneDrive, kept in a
Fluid container. Captured from the web client on 2026-09-17 (`notes
tab.har`); read-only here (`src/notes`, `TeamsClient::meeting_notes_link`,
`resolve_share`, `loop_snapshot`, `loop_ops`; the panel in
`src/ui/app/call_notes.rs`; `api-probe notes <meeting thread>` prints a page).

## Finding the page

`GET https://teams.cloud.microsoft/api/mcps/us/contents/?threadId=<meeting
thread>&iCalUid=<uid>&organizerId=<organizer oid>@<tenant id>&messageId=0`
with a token for `6bc3b958-689b-49f5-9006-36d165f30e00/.default` (the meeting
collab service). The organizer must carry the tenant: without it the service
answers 403 `CrossTenantRequest`. The calendar uid is the meeting thread's
`meetingInformation.iCalUid`. The answer's `resources[]` has one of
`type: "notes"` whose `location` is a sharing link
(`https://<tenant>-my.sharepoint.com/:fl:/g/personal/<user>/<id>?nav=…`).
The older host (`teams.microsoft.com`) takes `organizerEmail` and
`isSeriesMeeting` instead.

A recurring meeting keeps its notes under the *occurrence's* uid (captured
2026-09-23, `notes real.har`): the chat's `iCalUid` is the series master,
and asked with it the service lists the meeting's files but no notes. The
occurrence's uid is the master with the occurrence's date stamped into
bytes 16 to 19 of the global object id (`…82E008` `07EA0917` `90724A05…` for
2026-09-23; the master has `00000000` there), asked with
`isSeriesMeeting=true` and `x-ms-meeting-type: Recurring`; the answer's
notes resource names both (`metadata.iCalUid` the master,
`instanceICalUid` the occurrence). `notes::occurrence_ical_uid` builds it and
`find_meeting_notes_link` asks for today's occurrence first.

## Resolving the link

The link itself names the container (captured 2026-10-07, the web client
opening a colleague's notes): its `nav` parameter is percent-encoded base64
of a query string, `s=/personal/<user>&d=<drive id>&f=<item id>&c=/&fluid=1
&a=Teams&p=@fluidx/loop-page-container`; `d` and `f` with the link's host
are all the op-stream requests need (`LoopFile::from_link`). Graph's
shares (`GET /v1.0/shares/u!<base64url(link)>?expand=driveitem(…)`) is
the fallback for a link without them; asked for a notes page in a
colleague's OneDrive it answers 403 `accessDenied` ("the sharing link no
longer exists, or you do not have permission") though the container opens,
which is why the panel had failed on every meeting whose notes someone
else started.

## Reading the container

The web client's driver puts its headers in a multipart body (a CORS
bypass): `POST https://<host>/_api/v2.1/drives/<drive>/items/<item>/opStream/
snapshots/trees/latest?ump=1&mds=6291456`, `Content-Type:
multipart/form-data;boundary=<b>`, body

```
--<b>\r\n
X-CLP-Compliant-App: true\r\n
Authorization: Bearer <token for https://<host>/.default>\r\n
X-HTTP-Method-Override: GET\r\n
prefer: manualredirect\r\n
sl: <sharing link without its query>\r\n
_post: 1\r\n
\r\n
--<b>--
```

with no line break after the end marker (with one, the service answers 400
`corsBypassFailure`). `Accept: application/json, application/ms-fluid; v=1.0`
gets the snapshot in ODSP's compact form: a stream of marker codes building
sets and lists of strings (declared once, then referenced), integers and
blobs; the top set carries `lsn` (the sequence number covered), the tree
(`snapshot.treeNodes`) and the `blobs`. Decoded in `notes::compact`.

The page's text is in the data store whose `.component` blob names
`LoopCanvasComponentSingleton`, in its `text` channel: `content/header` is
the merge-tree chunk (`segmentTexts`: text runs and markers with `props`),
`content/catchupOps` the ops after the chunk. A paragraph's text comes
first, then the marker ending it, with `nodeType: "Paragraph"`,
`style!reference` (`Heading 1`..`3`), `list!reference` (`<level>;list!…;0`)
and, on an empty prompt paragraph, `placeholder!attributeText`. Ops: type 0
inserts `seg` at `pos1`, 1 removes `pos1..pos2`, 2 annotates that range
with `props`, 3 groups `ops`. Decoded in `notes::mergetree`.

Ops after the snapshot: the web client takes them over a socket
(`joinSession`, then socket.io). Ours polls `opStream?ump=1&filter=
sequenceNumber ge <lsn+1> and sequenceNumber le <lsn+5000>` every ten
seconds, and refetches the snapshot every sixth turn. The poll answered an
unedited page with none, so its shape when there are ops is unverified;
the snapshot turn covers a mismatch.

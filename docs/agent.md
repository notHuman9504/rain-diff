# Driving a running Rain (for agents)

## Quickstart for agents

The examples use PowerShell. Set `$r` to the Rain binary and choose a session name for
the review. For a branch, compare with the local default branch of the remote. Replace
`origin/HEAD` if the checkout has no such ref. For an already merged change, use the
two commit hashes you want to compare and omit `--merge-base`.

```powershell
$session = 'review-ACME-1'
& $r open HEAD origin/HEAD --merge-base --session $session --background
```

Start the [watch loop](#6-waiting-and-answering-with-rain-watch) in the background immediately.
It checks for pending work before waiting. Claim each question before reading the code (§6.1).
Use `health` to confirm `diffLoaded: true`, then inspect the reading order and send a Brief
with the outcome, core logic, details and tour (§4).

```powershell
& $r health --session $session
& $r triage --session $session
& $r brief set './brief.md' --session $session
& $r brief check --session $session
```

Fix reported issues and repeat the last two commands until the check succeeds. A
`brief-missing` event is a reminder to send this document. For larger changes or a
requested Map, run `& $r overview validate ./overview.json` before loading it with
`& $r overview set ./overview.json --session $session` (§10).

## 0. Review rounds

Import any draft findings with `& $r comment add '@findings.json' --session $session`.
After committing a fix, mark the relevant thread addressed and refresh the diff.
Use the thread ID from `comment get --format json` and the actual fix commit.

```powershell
& $r comment set-state k3x9f2 addressed --sha d4e5f6a --session $session
& $r reload --session $session
```

Keep listening between rounds. On `submitted`, run `& $r review get --session $session`
to read the verdict, summary and thread outcomes.

## 1. Open and find the window

`rain open [<target> [<base>]] [flags]` (or the same without `open`; a revision literally named
`open` needs the bare form) opens a window over `git diff <base> <target>`:

| Flag | Does |
|---|---|
| `<target>` / `<base>` | a commit-ish, or `.` (all uncommitted), `working` (unstaged), `staged`; base defaults to the target's parent (`HEAD` for `.`/`staged`) |
| `--merge-base` | diff against `git merge-base <target> <base>` |
| `--repo <dir>` | a repository to show; repeat for one window over several repos (default: the current folder) |
| `--session <id>` | session name; threads, viewed state and the reading place persist in `%LOCALAPPDATA%\Rain\sessions\<id>.json`. Default `<repo folder>-<branch or target>`, then `-uncommitted`/`-working`/`-staged` for those targets, then `-<16 hex>` from the repo paths as they are on disk (so another case, a trailing separator or a link to the same checkout gives the same name), target, base, `--merge-base` and `--include-untracked`; a different checkout or diff never reuses a window. `--ignore-whitespace` and `--context` are not part of the name: they reopen the same review. Fixtures use `fixture-<stem>-<16 hex>` from the patch's path. A session saved by an older Rain under the name without `-<16 hex>` (`<repo folder>-<branch or target>…`, `fixture-<stem>`) keeps that name while no session of the new name is saved and it was last opened on the same checkout or patch. Pass `--session` to choose the name yourself (it is used as given) |
| `--last` | reopen the most recently saved session as it was opened |
| `--background` | start detached, print the handshake and exit; while the window has no brief, one `next: send a brief …` line follows on stderr (stdout is the handshake alone) |
| `--port <n>` | preferred port (the next free one is used when taken) |
| `--comment <JSON or @file>` | comment imports to load at start (repeatable) |
| `--overview <file>` | overview document to load at start |
| `--include-untracked` | show untracked files as added |
| `--ignore-whitespace` / `--no-ignore-whitespace` | hide / show whitespace-only changes (shown by default) |
| `--context <n>` | context lines (default 3) |
| `--clean` | start from an empty session |
| `--goto <repo/path:line>` | open at that line |
| `--fixture <file.patch>` | show a patch file instead of running git |
| `--keep-alive`, `--no-open` | accepted for difit compatibility; no effect |

- **Handshake.** `rain … --background` prints one line and exits:
  `{"port":4966,"url":"http://localhost:4966","pid":12345,"token":"<32 hex>"}`. `token` is the
  window's secret (also in its lock file, readable only by you; see §2). `"readOnly":true` is added
  when another window already holds the session (two opens raced): that window serves the session
  but refuses every change with **423** and a message naming the window that holds it, and the CLI
  warns on stderr. Use `--session <id>` (which finds the holder through the lock), not that port.
  A window whose session lock could not be taken (an I/O error on the lock file) opens the same
  way: read-only, `"readOnly":true`, with the cause on its stderr, in its status line and in the 423.
- **By session.** Every client subcommand takes `--session <id>` instead of `--port <port>`: the
  port comes from the lock file `%LOCALAPPDATA%\Rain\sessions\<id>.lock`
  (`{"port","pid","startedAt"}`, written while the window runs, removed when it closes). Both given:
  `--port` wins. Neither: `RAIN_PORT`, then `RAIN_SESSION` from the environment (the question
  launcher sets both, §6). A missing lock prints `Error: No Rain is open for session <id> (no …)`;
  a lock whose window is gone prints `… is not running (stale lock …)`; exit 1 either way.
- **Reuse.** Opening a session whose window is already running starts nothing: it prints that
  window's handshake with `"reused":true`
  (`{"port":4966,"url":"http://localhost:4966","pid":12345,"reused":true,"token":"…"}`), after handing it the
  call's `--comment` imports (author-less, the reviewer's, as on a fresh open), `--overview` and
  `--goto`. `--clean` is ignored then (with a warning). Two windows never write one session file.
- **Reopen the last one.** `rain open --last [--background]`: the most recently saved session,
  opened with the repos, revisions and diff flags it was last opened with (kept in
  `%LOCALAPPDATA%\Rain\launches\<id>.json`); `--port`, `--goto`, `--comment` given with it still
  apply. A session saved before launch records existed says so and exits 1.
- **Check it.** `rain health` (`GET /api/health`):
  `{"ok":true,"app":"rain","appVersion","pid","session","version","repos":["server"],"threads","notes",
  "targetSha":[{"repo","base","target"}],"diffLoaded":true,"stale":false,"round":1,"agent":{"state":"idle","seenAgo":3},
  "asks":{"running":0,"queued":0},"lock":{"path":"…\\review-ACME-1.lock"}}`.
  `repos` lists the window's repo ids. `GET /api/lock` → `{"path","lock":{"port","pid","startedAt"}}`.

## 2. Rules for every request

- Base URL `http://localhost:<port>`. `POST`/`PUT` need `Content-Type: application/json`
  (`PUT /api/brief` also takes `text/markdown`, §4.1).
- No `Origin` or `Sec-Fetch-*` header (browser requests get **403** `Browser requests are not accepted`), and the
  `Host` must be `localhost`, `127.0.0.1` or `[::1]` with the port (else **403**
  `Unexpected Host header`). A non-JSON `POST`/`PUT` gets **415**
  `Content-Type must be application/json`.
- **Paths.** In a one-repo window a path is repo-relative (`src/x.cs`). In a multi-repo window
  write `<repoId>/<path>` (`server/src/x.cs`); a known repo id prefix is split off. `--repo <id>`
  (CLI) or `?repo=<id>` (HTTP) instead makes the path relative to that repo.
- **Lines** are 1-based numbers of the new file (`side: "new"`, default) or of the old file
  (`side: "old"`, for lines that exist only on the deleted side).
- **`@file`.** Arguments that take `JSON|@FILE` or `TEXT|@FILE` read the file when the value starts
  with `@`. PowerShell treats a bare `@name` as splatting, so quote it: `--body '@C:\tmp\note.md'`.
  Leave the value out to read stdin.
- **Token.** Send the window's token as `X-Rain-Token: <token>` on writes (the CLI finds it in the
  lock file by port or session and sends it itself). Without it every route still works, except
  that a new reviewer question (or an `answer` set to `queued`) does not start the window's
  answerer: the thread is kept and waits for the user's Ask. Reads need no token.
- **Read-only window** (`"readOnly":true` in the handshake): every route that changes the session
  answers **423** `This window is read-only: another Rain window (pid N, port P) holds session <id>…`
  (or `… its session lock <path> could not be taken (<cause>).`);
  reads, `reload`, `close`, `presence`, `goto` and `highlight` still work.
- **CLI errors** print `Error: <text>` on stderr and exit 1; connection failures print
  `Error: Cannot connect to Rain server on port <port>. Is the server running?`.

### Retrying HTTP writes

Choose a fresh, non-secret operation ID before the first send. Save it alongside the request.
Send it as one `Idempotency-Key` header of 1–128 visible ASCII characters. After a timeout,
repeat the identical request with that same ID. For example, if you lost the response to
the following request, repeat it with the original UUID. A second review needs a new UUID.

```http
POST /api/review HTTP/1.1
Host: localhost:4967
Content-Type: application/json
Idempotency-Key: 12c8d701-822e-4a1a-af71-23ef02e973a4

{"verdict":"approve"}
```

- Supported writes are POST to `/api/comment-imports`, `/api/comments`, comment state and claim,
  `/api/notes` and `/api/review`, PUT to `/api/brief` and `/api/overview`, and DELETE for an
  individual note or comment. Window controls and reads reject the header. The CLI uses
  ordinary requests. The header is optional.
- Each session keeps the last **128 successful keyed operations** in insertion order. A replay
  returns the original success response without creating another event, changing state or
  extending retention. It compares the method, URL including query, exact body bytes,
  Markdown mode and whether the token was trusted. A valid different request with the same
  key returns **409**. Normal request validation still applies. Rejected writes consume no slot.
- A keyed comments POST omits the thread list. Use the comments read route for current state.
  A keyed result over 8 KiB returns `success`, `responseOmitted` and `sessionVersion` on both
  the first response and replays. Read the resource to obtain current details.
- A **503** reporting an in-memory change means persistence failed. Retry with the same key
  while the window is open. The next attempt saves the latest session. File-backed sessions
  store receipts and changes in one snapshot. After eviction, a clean start, an older backup
  restore or opening in a version that discards receipts, reconcile against current state before
  retrying. Sessions without a file keep receipts only for the life of the process.

Navigation requests can return **503** when the window queue is full. Retry after it drains.
Reload and close coalesce and remain available on a failed load. Event cursors belong to one
server process. Reset the cursor and reread state after a restart or a gap. An event reports a
change in memory and can arrive before a disk write succeeds.

## 3. Triage — `rain triage`

```powershell
& $r triage --session review-ACME-1                 # text: shape, groups, facts, then every file in reading order
& $r triage --session review-ACME-1 --format json   # GET /api/triage
```
`GET /api/triage` → `{"shape":"dense","sort":"risk","groups":[{"group":"formatting-only","count":5,"lines":120,
"trusted":true,"reason":"-w empty"}],"items":[{"key","group","reason":{"group","trusted","text"},"risk"?,
"why"?,"realLine"?,"pair"?,"movedFrom"?,"flow"?}],"facts":{"files","lines","real","tests","testsAdded",
"testsRemoved","testsOff":[{"key","line","marker"}],"migrations","renames","binaries","uncited"?}}`.
Groups: `must`, `review`, `skim`, `tests`, `moves`, `formatting-only`, `generated`, `lockfile`,
`huge`, `binary`, `ignored`. `items` is the one order the reviewer walks. With
Smart sort on, `sort` is `flow`: the real changes run in code-flow order across `must`, `review` and
`skim`, and `flow` is `{"entry","step","depth","from"?,"via"?}` (the file the flow starts at, the
place in it, and which file calls this one by which name). Read this instead of the
whole diff: write findings on the real changes, explain the groups in the Brief. Before the window
has published a triage the route answers `{"diffLoaded":false,"groups":[],"items":[]}` and the text
form says the diff is not loaded yet.

## 4. The Brief — `rain brief set`, `rain brief get`, `rain brief check`

```powershell
& $r brief set '@C:\tmp\brief.json' --session review-ACME-1   # PUT /api/brief
& $r brief set C:\tmp\brief.md --session review-ACME-1        # the same Brief written as Markdown (§4.1)
& $r brief get --session review-ACME-1                        # GET /api/brief
& $r brief check --session review-ACME-1                      # exit 1 for citation, coverage or revision errors
& $r brief check --session review-ACME-1 --format json
```
The document (`rain-brief/v1`; ids are yours and must stay stable between versions, Rain assigns
`how.N` when one is missing):
```jsonc
{ "format": "rain-brief/v1", "title": "Vouchers at checkout",
  "writtenAgainst": [{"repo":"server","sha":"a1b2c3d"}],
  "plainLanguage": {"id":"plain-language", "text":"md", "cites":[Cite]},
  "coreLogic":     {"id":"core-logic", "text":"md", "cites":[Cite]},
  "intent":     {"id":"intent", "text":"md", "cites":[Cite]},
  "how":        [{"id":"how.1","title":"The API records a voucher","text":"md","cites":[Cite]}],
  "invariants": [{"id":"inv.1","text":"voucher ≤ account total","enforced":[Cite],"tested":[Cite]}],
  "notChanged": {"id":"not-changed","text":"md"},
  "notCovered": {"id":"not-covered","text":"md","paths":["server/src/Migrations/*Snapshot.cs"]},
  "verify":     {"id":"verify","text":"md"},
  "tour":       [{"id":"tour.1","title":"The endpoint","text":"1–3 sentences","cite":Cite}] }
// Cite = {"path":"<repo>/<path>","lines":[a,b]?,"side":"new"|"old"?,"thread":"F1"?}
```
The Overview opens in **Brief**. Write an outcome in **Plain language** (about 25–50 words)
and explain the mechanism in **Core logic** (about 30–60 words). Include an essential caveat
in the paragraph it qualifies. Each section should make sense on its own. Use names and facts
the reviewer can understand without a ticket or findings list. **Detailed** also shows the
implementation steps, invariants, unchanged behavior, verification and sources. Older Briefs
can still use their existing sections. The Overview embeds a readable graph view when one fits.
A compact graph scope works well for this preview. Expand it into its Map tab, and use Back to
Overview to return to the same reading position. Detailed links to other Map diagrams.
See the [checkout example](../fixtures/brief/checkout.md).

The tour defaults to one step per `how[]` citation. Put a reference such as `File.cs:27-31`
in backticks to link it in the text. Rain underlines names it can match to a file in the diff.
Click an inline link to preview the lines or hold Ctrl or Command while clicking to jump there.
For a source listed below a section or tour step, hover or press Space to preview it.
Click or press Enter to jump. An unresolved name stays plain text.

`PUT` → `{"success":true,"version":2,"stale":false,"threadsMoved":0}`; 400
`Invalid brief: …` (not an object, or another `format`). `GET` →
`{"brief","version","stale","check":{"phantomPaths":[],"citesOutsideDiff":[{"section","path","lines"}],
"filesNotCited":[],"stale":[{"repo","written","loaded"}],"opaqueLabels":[{"section","label"}],
"proseWarnings":["message"]},"verify":{"items":[{"text","done","source"}],
"removed":[]}}` (`verify`: §4.2). `check` text lines:
`phantom path: <path> (not in the diff)`, `cite outside the diff: <section> cites <path>:<a>-<b>`,
`not cited: <key>`, `stale: <repo> written against <sha>, loaded <sha>`, or
`brief check: nothing to fix`. Generated, formatting-only and `notCovered` files are never
"not cited". The check reports opaque prose labels such as `AC1` or `F01` as
`warning: opaque label in <section>: <label> (spell out what it means)`. Rain recognizes
keyboard instructions such as “Press F12” or “Ctrl+F12”. “See F12” still needs an explanation.
The `proseWarnings` list flags missing or empty opening sections, Plain language above 50 words,
Core logic above 60 words and file paths written directly in prose. Put source paths in backticks so Rain can display a
clickable filename. Both lists are advisory, including for older Briefs. Rain omits empty lists,
leaves stored text intact and keeps the same exit status.
A `PUT` re-anchors the threads on Brief sections (§5.6).

Every `text` field is **CommonMark** and is rendered: bold, italics, code, lists, links and fenced
code show as such. Headings inside a body are demoted below the section's own title, so write
`###` freely without breaking the page. Code spans that read as a path (`File.cs`, `a/b.ts:27-31`)
become clickable citations. Rain shows the filename and any line range. It adds the distinguishing
folder when names collide, for example `api · lib.rs:12`. Keep the full source key in the document
so readers can preview the code or jump to the correct file.

### 4.1 Writing the Brief as Markdown

Instead of JSON, send one Markdown document: `rain brief set brief.md` (or `'@brief.md'`, or text
starting with `#` on stdin), or `PUT /api/brief` with `Content-Type: text/markdown`. Rain converts it
to the same `rain-brief/v1` document and runs the same check, so `brief get` shows JSON either way.

````markdown
# Vouchers at checkout
## Plain language
Customers can add a voucher at checkout. The account total includes the voucher as soon as it is saved. An invalid amount leaves the balance unchanged.
## Core logic
The checkout API checks that the amount is positive before asking the service to save the voucher. The account query then includes the new voucher when it recalculates the total.
## Intent
Customers who pay without a voucher can keep using the existing checkout flow.
## How it works
### The API records a voucher {#how.api}
`POST /voucher` validates the amount. Cites: `server/src/Api/Voucher2Controller.cs:20-27`
## Invariants
- A voucher is never more than the account total. {#inv.cap}
  Enforced: `server/src/Api/Voucher2Controller.cs:23` Tested: `app/src/app/voucher1/voucher1.service.spec.ts`
## Not changed
## Not covered
Generated i18n files.
```paths
app/src/assets/i18n/*.json
```
## Verify by hand
## Tour
1. **The endpoint** `server/src/Api/Voucher2Controller.cs:20-27` Start where a voucher enters the system.
````

| Markdown | Becomes |
|---|---|
| `# Title` (first line, once) | `title` |
| `## Plain language`, `## Core logic` | `plainLanguage`, `coreLogic`: optional opening sections; each keeps its Markdown body and cites |
| `## Intent`, `## Not changed`, `## Verify by hand` (or `## Verify`) | `intent`, `notChanged`, `verify`: the body as written; an empty section is left out |
| `## How it works` (or `## How`), then `### Step title` per step | `how[]`: `title` = the heading, `text` = its body; only `###` splits, deeper headings stay in the text |
| `## Invariants`, one list item each | `invariants[]`: `text` = the item up to `Enforced:` / `Tested:`; the code spans after each label fill `enforced` / `tested` |
| `## Not covered` | `notCovered`: the text, plus the lines of a ```` ```paths ```` fence as `paths` (globs) |
| `## Tour`, one list item each | `tour[]`: the first `**bold**` = `title`, the first code span = `cite`, the rest = `text` |
| a code span that reads as a path in Plain language, Core logic, Intent, How, Not changed or Verify | added to that section's `cites` (once each) and kept in the text |

- **Stable ids.** Put `{#id}` at the end of a heading (`### The API records a voucher {#how.api}`,
  `## Intent {#why}`) or of a list item (`... total. {#inv.cap}`). Without one, ids are assigned as
  for JSON (`plain-language`, `core-logic`, `intent`, `how.N`, `inv.N`, `not-changed`, `not-covered`, `verify`, `tour.N`), which
  move when you insert a step; give ids to anything a reviewer may already have commented on.
- **A path** is a code span with a `.`, no spaces or brackets, optionally ending `:a` or `:a-b`
  (`server/src/x.cs:20-27`). Code inside fenced blocks never counts.
- **`writtenAgainst`** is filled from the window's loaded shas. A side, a thread link or a cite not
  mentioned in the text need the JSON form.
- **Errors** are a 400 that names the line: ``Invalid brief: line 4: unknown section `## Risks`; use
  one of: Plain language, Core logic, Intent, How it works, Invariants, Not changed, Not covered, Verify by hand, Tour``. Section names are
  case-insensitive; each appears once; text goes under a `##` section; How text sits under `###`
  steps; Invariants and Tour are list items; a tour step needs a bold title and a path.

### 4.2 The Verify checklist and the reviewer's edits

Verify's list items (or, without a list, its paragraphs) become a checklist floating over the diff.
The reviewer ticks items, rewords or removes any of them, including yours, and adds their own; all of
it is saved in the session apart from the Brief, so it survives a reload, `rain reload` and a new
`brief set`. After a new Brief the list is: your new items in order, each replaced by the reviewer's
rewording of it (matched by its exact old text) and minus the ones they removed; then rewordings of
items your new Brief no longer has (an edit is never dropped); then the reviewer's own items. An item
you drop that the reviewer never touched goes away; one they removed stays removed if you send it
again. A tick follows its item through a rewording.

Read the list as the reviewer has it from `rain brief get` (`GET /api/brief`) → `verify`:
`items[]` in screen order, each `{"text","done","source"}` with `source` `brief` (yours, untouched),
`edited` (yours, reworded by the reviewer) or `added` (theirs); `removed[]` is the text of your items
they removed. Rain never writes the edits back into the Brief.

## 5. Comments (threads)

Threads are the review conversation; the user reads and answers them in the window. Notes (§7)
never come back through comment readback.

### 5.1 Add — `rain comment add`
```powershell
& $r comment add '[{"type":"thread","filePath":"server/src/VoucherService.cs","position":{"side":"new","line":27},"body":"F1 issue (blocking): amount is not validated.","author":"claude"}]' --session review-ACME-1
& $r comment add '@C:\tmp\findings.json' --session review-ACME-1 --repo server --kind issue
& $r comment add --file server/src/VoucherService.cs --lines 27-31 --kind suggestion --body 'Move RefreshTotal into the unit of work.' --session review-ACME-1
& $r comment add --file server/src/VoucherService.cs --file-level --body '@C:\tmp\why.md' --session review-ACME-1
& $r comment add --pr-level --kind question --body 'Is a migration needed for existing accounts?' --session review-ACME-1
```
- JSON: one import or an array, as text, `@file` or stdin:
  `{"type":"thread","filePath","position":{"side":"new","line":12 | {"start":12,"end":18}},"body",
  "author"?,"kind"?,"blocking"?,"target"?,"state"?,"answer"?}`.
- `--kind comment|issue|question|nit|suggestion|praise` sets the kind of every thread that names
  none. A body starting `F1 issue (blocking):` reads as kind `issue`, blocking, without `--kind`.
- `--file-level` turns every thread into a file-level one (`target.kind = file`, shown under the
  file header); `--pr-level` into one about the whole change (`filePath: "@pr"`, top of the
  Conversation). Position defaults to line 1 for both.
- Flag form (one thread): `--body` with `--file` + `--line`/`--lines` [`--side`], or `--file
  --file-level`, or `--pr-level`.
- A `filePath` / `--file` is `<repo>/<path>`, or `<path>` with `--repo <repo>` (or `"repo"` in the
  JSON); with one repo open the bare `<path>` works too. With a repo named, the path is taken as
  written.
- `--author` (default `claude`) fills every thread or reply that names none, in both forms. An
  empty author (`--author=`) means the reviewer: a reviewer's `kind: question` starts the window's
  answerer (over HTTP only with the window's token, §2).
- HTTP: `POST /api/comment-imports[?repo=server]` →
  `{"success":true,"changed":true,"count":1,"importId":"<sha256>","warnings":[]}` (the CLI prints
  `{"success","importId","count","warnings"}`). The same file, side, line and body twice is not added
  again. 400 `Invalid comment import data`. Warnings (an import that didn't anchor or apply) print
  as `Error: <text>` after the JSON and exit **3**, for `comment add` and `comment reply` alike.

### 5.2 Comments on the Brief, the Map and notes
Artifact threads use a virtual `filePath` and a `target`:

| On | `filePath` | `target` | Readback location line |
|---|---|---|---|
| Brief section | `@brief` | `{"kind":"brief","section":"how.2","quote":"same unit of work"}` | `Brief › How 2 "One Voucher row in the same unit of work" (quote: "same unit of work")` |
| Map node | `@map` | `{"kind":"node","node":"voucher-service","view":"architecture"}` | `Map › node voucher-service (VoucherService, server/src/Services/VoucherService.cs)` |
| Note | `@note:<noteId>` | `{"kind":"note","note":"k7p2qa"}` | `Note k7p2qa on server/src/Api/VouchersController.cs:L22 "Order matters…"` |
| File | the file | `{"kind":"file"}` | `server/src/Api/VouchersController.cs (file)` |
| Whole change | `@pr` | `{"kind":"pr"}` | `Review (whole change)` |

Position is `{"side":"new","line":1}`. The user writes most of these from the window (`c`/`?` on a
Brief section, a Map node or a note); you read them like any thread and reply by id. difit's own
readers see a thread on a strange path; Rain and agents read `target`.

### 5.3 Read back — `rain comment get`
```powershell
& $r comment get --session review-ACME-1 --format json
& $r comment get --session review-ACME-1 --format text --repo server
& $r comment get --session review-ACME-1 --all          # also resolved, dismissed and addressed threads
```
HTTP: `GET /api/comments-json[?repo=][&all=1]` → `{"version":3,"threads":[…]}` (difit's shape,
byte-compatible for threads without round-3 data), `GET /api/comments-output[?repo=][&all=1]` →
the prompt text. Without `all` only **open** threads are listed. With one repo open, `--repo`
with its id lists every thread, also those made in the window (their `repo` is empty). Round-3 fields on a thread (each
only when set): `kind`, `blocking`, `state` (`open|addressed|resolved|dismissed`), `stateSha`,
`stateAt`, `dismissReason`, `anchorState` (`placed|moved|outdated|orphaned`), `anchorHow`
(`exact|fuzzy|renamed|section-id|node-id|label`), `orphan` (`{"reason","lastSeenSha","snapshot","at"}`;
reasons `line-deleted|file-deleted|file-renamed|content-rewritten|section-removed|node-removed|note-removed|ambiguous|left-diff`;
`left-diff`: the file is no longer in the diff, e.g. its change was reverted),
`codeSnapshot` (the code it was written against, never replaced), `target`, `answer`
(`{"status":"queued|answering|answered|failed|timeout|cancelled","by":"attached|launcher","startedAt","endedAt","error","messageId"}`).
In text, such a thread reads (after its location line):
```
[id f1] kind: issue (blocking) · state: open · anchor: orphaned(line deleted)
Last seen at a1b2c3d (src/a.rs:L3):
```
then the fenced snapshot (`>` marks the anchored lines), or `Code:` with the snapshot, and
`Answer: answered by claude (attached)` on questions.

### 5.4 Reply — `rain comment reply`
```powershell
& $r comment reply --session review-ACME-1 --thread k3x9f2 --body 'Fixed in d4e5f6a.'
& $r comment reply --session review-ACME-1 --thread k3x9f2 --body '@C:\tmp\reply.md' --author claude
& $r comment reply --session review-ACME-1 --file server/src/VoucherService.cs --line 27 --body 'Done.'
& $r comment reply --session review-ACME-1 --file server/src/VoucherService.cs --lines 27-31 --side new --body 'Reworked.'
```
By id, or by the exact line (`--line`) or range (`--lines`) a thread hangs on (`--side old` for
deleted lines). `--file` is `<repo>/<path>`, or `<path>` with `--repo <repo>`; with one repo open
the bare `<path>` works too. A path found as written wins over reading its first folder as a repo
id. HTTP: `POST /api/comment-imports` with
`{"type":"reply","threadId":"k3x9f2","body":"…","author":"claude"}`. No match: the reply JSON, then
`Error: No thread with id k3x9f2.` and exit 3. Your reply on a **question** marks its answer
`answered`.

### 5.5 Settle — `rain comment set-state`, `rain comment resolve`
```powershell
& $r comment set-state k3x9f2 addressed --sha d4e5f6a --session review-ACME-1   # you fixed it; the user confirms
& $r comment set-state k3x9f2 dismissed --reason out-of-scope --session review-ACME-1
& $r comment set-state k3x9f2 open --session review-ACME-1
& $r comment resolve k3x9f2 a81bc0 --session review-ACME-1
& $r comment resolve --file server/src/VoucherService.cs --line 27 --side new --session review-ACME-1
```
- `addressed` (with the commit that fixes it) is what an agent sets: the thread waits in the user's
  "Addressed?" list until they confirm (`a`) or reopen it. Leave `resolved` to the user unless
  asked. `dismissed` needs `--reason false-positive|out-of-scope|style|duplicate|other`.
  `--author` defaults to `claude`.
- HTTP: `POST /api/comments/<id>/state` `{"state","sha"?,"reason"?,"author"?}` →
  `{"success":true,"threadId","version","changed"}`; 400 `Dismissing needs a reason`, 404
  `Thread not found: <id>`.
- `comment resolve` (alias `remove`) = state `resolved`. **Changed from difit:**
  `DELETE /api/comments/<id>` no longer deletes; it resolves and keeps the history (same reply
  `{"success":true,"threadId","version"}`, 404 unchanged). The thread leaves the default readback;
  `--all` / `?all=1` still shows it. `--file … --line N` resolves every thread covering that line
  (`--file` in the forms of §5.4).
  Prints `{"success":true,"resolved":["k3x9f2"],"notFound":[],"errors":[]}`.

### 5.6 How threads survive new code
On every load and reload each thread runs the re-anchor ladder against the code it was written on
(`codeSnapshot`): same text at the anchor → placed; same text elsewhere (ranked by neighbouring
lines) or through git's line map → `moved(exact)`; the file renamed → `moved(renamed)`; the text
changed under it but its neighbours match → `outdated` (an agent reply after the change, or new code
overlapping it, makes it "addressed?" — a suggestion the user confirms, never automatic); nothing →
`orphaned` with a reason and `orphan.snapshot` = the code as it was, with its sha. Orphans never
disappear: the user re-attaches them (`Attach here`) or closes them. Brief threads follow the
section id, then the quote (`moved(fuzzy)`), else `orphaned(section removed)` with the section text;
Map threads follow the node id, then its label (`moved(label)`); note threads follow the note.

## 6. Waiting and answering with `rain watch`

```powershell
& $r watch --for agent --kinds ask,submitted,brief-missing --since 41 --session review-ACME-1 --timeout 60
& $r watch --kinds ask --since 41 --session review-ACME-1 --format text
& $r watch --session review-ACME-1 --author you          # every kind, leaving out the user's own events
```
- Typed deltas from the window's event ring (500 kept). `--kinds` (comma-separated; default every
  kind): `thread`, `reply`, `disposition`, `state`, `viewed`, `ask`, `answer`, `submitted`,
  `reload`, `presence`, `brief`, `notes`, `overview`, `brief-missing`.
- `--since <seq>`: the `seq` of the last reply you read; default the newest now, so the next event
  returns. `--timeout S`: default 25, the server caps it at 60.
- `--for agent`: you are the **attached agent**. The wait keeps your presence alive (`idle`, the
  dot in the window), and your own events (`author` = `claude`, or `--author <name>`) are left out,
  so your reply never wakes you.
- Exit **0** with events; exit **2** when the timeout passed with none (JSON still printed,
  `"changed":false`; keep its `seq`); exit 1 on errors.
- HTTP: `GET /api/events?kinds=reply,ask[&since=<seq>][&for=agent][&author=claude][&timeout=]` →
  `{"version","seq","changed","gap","events":[{"seq","at","kind","author"?,"thread"?,"data"?}],"presence"}`.
  A reply with matches returns the last matching `seq`. On timeout the cursor advances through
  the events checked by that filter and never moves backwards. Keep a separate cursor per filter.
  `"gap":true` means events after `since` fell off the ring. Run `rain next` (§6.4) before going on.
  `--format text`: `seq N: K event(s)`, then `#<seq> <kind> <thread> by <author> <data>` per line.

Start with a snapshot of pending work. Use its sequence number for the first wait so
a question that arrives during setup is included. A timeout can advance the cursor,
and a gap can occur even on an empty response. Use the same `$session` as in the
quickstart and keep a separate cursor for each filter.

```powershell
$kinds = 'ask,submitted,brief-missing'
$batch = $null
while ($true) {
  if ($null -eq $batch -or $batch.gap) {
    $out = & $r next --format json --session $session
    if ($LASTEXITCODE -notin 0, 2) { break }
    $pending = $out | ConvertFrom-Json
    # On a gap, reconcile $batch.events with $pending.items by thread and round.
    foreach ($item in $pending.items) { <# Handle outstanding work once (§6.4). #> }
    $seq = $pending.seq
  }
  $out = & $r watch --for agent --kinds $kinds --since $seq --timeout 60 --session $session
  if ($LASTEXITCODE -notin 0, 2) { break }
  $batch = $out | ConvertFrom-Json
  $seq = $batch.seq
  if ($batch.gap) { continue }
  foreach ($event in $batch.events) { <# Take each event, then resume the wait. #> }
}
```

After a window restarts, begin again with `next`. For a watcher with retries and explicit
exit codes, see [rain-watch.ps1](../skills/rain/rain-watch.ps1).

### 6.1 Questions (Comment vs Question mode)
The reviewer's composer has two modes. **Comment** posts a review comment; nothing is expected of
you until you read it. **Question** (`?`, or `@claude` in a comment, or a reply on a question
thread) posts a thread with `kind: question`, `answer.status: queued` and pushes an `ask` event:
`{"threadId","question","filePath","repo","anchor","target","excerpt","title"}`. The user expects
an answer **now**, inline, as a reply to that thread.

Contract for the attached agent:
1. Hold `rain watch --for agent --kinds ask,…` while you work; that marks you attached.
2. On an `ask`, **claim it at once**, before reading any code:
   `rain comment claim --thread <threadId>` (and `rain presence working --on <threadId>` for the
   one your main thread answers; the card then reads `Claude is answering… 12 s`). A claimed
   question is yours: the launcher stays off it until you reply, however long you go without a
   heartbeat, up to `ask.timeoutSec` (120 s). `--release` gives it back to the launcher at once.
3. Your main thread answers one question at a time. If it is free, answer: read what you need
   (`comment get --format json`, the files), then `rain comment reply --thread <threadId> --body '…'`
   — ≤ 150 words, cite `path:line`, say when the answer is not in the code you read. Do not edit
   files to answer a question.
4. If the main thread is busy with another question, or several asks arrive in one batch, spawn
   one helper agent per extra question with a self-contained brief: the question, `threadId`, file
   and excerpt, the session name, the review's intent, and a summary of anything already
   discussed. Each helper claims its thread (claims need no watch), reads the code and replies
   with `comment reply --thread <id>`.
5. Restart your watch straight away after taking an `ask`, so you never stop listening.
   `rain presence idle` once every answer is posted. Your reply sets `answer.status = answered`
   and releases the claim (on a comment thread an `@claude` reply asked on too) and moves the
   thread to the user's "Waiting on you".
6. An `ask` with no thread and `data.request: "brief"` is the Overview's *Ask the agent to write
   one*: write the Brief (§4) and `rain brief set` it; no reply. The window offers it only while
   an agent is attached, and the launcher never takes it.
6. A `brief-missing` event (no thread, `data.request: "brief"`) comes once, about 2 minutes after
   you first attach while no brief is set: write the Brief and `rain brief set` it, as for 5.

`rain comment claim --thread <id> [--release]` is `POST /api/comments/:id/claim` `{"release"?}` →
`{"success","threadId","claimed","changed"}`; it marks a pending answer `answering` by `attached`
(`claimed: false` when nothing is pending, for example the question is already answered).

The attached agent counts as attached while it was heard from (a post or a `for=agent` wait)
within `ask.handoffSec`, and never less than 15 s. An `ask` delivered while you are attached is
yours for `ask.handoffSec` (default 20 s) even if your heartbeat goes quiet meanwhile; claim it
within that time. Questions queue for you: one asked while you hold another waits without a
countdown, and each gets its own `ask.handoffSec` once it is next. If you answer, or claim, a
question the launcher is already running, the run stops, its late answer is never posted, and
the answer reads `by: attached`.

The launcher, `claude -p`, is only the fallback. It answers when no agent does: if no agent is
attached, or the attached one is `working` on something that is not a question, `blocked` or
`offline`, or it has not claimed the question within `ask.handoffSec`, or it holds a question
(claimed, or queued behind one) for longer than `ask.timeoutSec` with no reply. Rain then runs
`ask.command` from `settings.json` (default
`claude -p --output-format text --allowedTools Read,Grep,Glob --add-dir {repos}`) with the prompt on
stdin: a fixed preamble, the session title and shas, the Brief's intent and the `how` sections
touching the file, the anchored excerpt (withheld for `ask.redact` paths), the thread so far and
the question. Its stdout becomes a reply by `claude` with `answer.by = "launcher"`; a non-zero exit
or empty output marks it `failed` (stderr head on the card, `Retry`), `ask.timeoutSec` (120)
`timeout`. It runs in Rain's own empty folder (`%LOCALAPPDATA%\Rain\run`), never the repo, so a
program planted in the repo can't be picked up (`{repos}` gives it the repos; `--add-dir={repos}`
inside a longer word repeats it once per repo). It runs with `RAIN_PORT`, `RAIN_SESSION`,
`RAIN_THREAD` set, so `rain comment get` and `rain goto` work from inside it without flags. Nothing leaves the machine unless that command sends
it; the default `claude -p` sends the prompt to the user's Claude account, so the launcher waits
until the user allows it once (the toast's `Allow`, or `Ask: allow` in the palette; stored as
`ask.allowed`). A `claude` command also gets `--disallowedTools "Read(//**/<glob>)"` for each
`ask.redact` glob, so it cannot open those files itself; a glob matches at any depth for both
(`config/prod.json` also withholds `server/config/prod.json`). `watch --for agent --kinds ask`
still delivers asks a launcher took; skip a thread whose `answer.by` is `launcher` and whose status
is not `failed`.

### 6.2 Presence — `rain presence`
```powershell
& $r presence working --on k3x9f2 --session review-ACME-1
& $r presence blocked --reason 'needs a database' --session review-ACME-1
& $r presence done --session review-ACME-1
```
States `idle|working|blocked|done|failed|offline`. HTTP: `POST /api/presence`
`{"state","on"?,"reason"?}` → `{"success":true}`; `GET /api/presence` →
`{"state","on","reason","seenAt","seenAgo"}`. With no heartbeat (a post or a `for=agent` wait) for
60 s you read as `offline`.

### 6.3 The round-2 wait — `rain comment wait`
`rain comment wait [--since <version>] [--timeout S] [--format json|text]` (`GET /api/events` without
`kinds`) is kept: it waits for any session change and prints every open thread and note
(`{"version","changed","threads","notes"}`); exit 0 / 2 as above. `--since` here is the session
`version` (from `health`), not an event `seq`.

### 6.4 What is waiting on you — `rain next`
```powershell
& $r next --session review-ACME-1                 # text; exit 0 with something waiting, 2 with nothing
& $r next --session review-ACME-1 --format json   # GET /api/next
```
One call that lists everything the agent owes the reviewer, in the order to take it up. Call it
first: when you attach, after your context was compacted, after a `"gap":true`, and before you say
you are done. It only reads: it claims nothing, changes nothing, is no heartbeat, and works in a
read-only window. Nothing is stored for it; every item comes from the threads, rounds and brief.

| `kind` | Waiting because | Do |
|---|---|---|
| `question` | a question is queued for you (`answer.status: queued`), or its answer `failed` / `timeout` and the reviewer still has the last word | `rain comment claim --thread <threadId>`, then `rain comment reply --thread <threadId>` (§6.1) |
| `reply` | the reviewer had the last word on a thread that is `open`, or `addressed` and they wrote after that | `rain comment reply --thread <threadId>`, or fix and `rain comment set-state <threadId> addressed --sha <sha>` |
| `claimed` | you claimed a question and have not replied (`answer.startedAt` is when) | `rain comment reply --thread <threadId>`, or `rain comment claim --thread <threadId> --release` |
| `verdict` | the last finished round (any verdict) has had no answer from you: no reply or `addressed` after it and no other sha loaded | `rain review get`, then act on it |
| `brief` | `reason: missing` (no brief is set) or `stale` (written against another sha than the one loaded) | `rain brief set`, then `rain brief check` (§4) |

Items come in that order, and oldest first within a kind. Left out: `resolved` and `dismissed`
threads, threads where you had the last word, and questions the launcher holds (`answer.by:
launcher` while pending).

`GET /api/next` → `{"waiting":2,"round":1,"seq":41,"items":[…]}`. `waiting` is `items.length`;
`seq` is the newest event at the time of the read, so `rain watch --since <seq>` misses nothing that
happens after it. A thread item is `{"kind","threadId","filePath","repo"?,"position","span"?,
"where","threadKind","blocking"?,"state","target"?,"answer"?,"text","at"}`: `position`, `target` and
`answer` as on a thread (§5.3), `where` the location line of `comment get`, `text` the reviewer's
last message cut to 400 characters (`comment get` has the whole thread) and `at` when they wrote it.
The others: `{"kind":"verdict","round","verdict","text","at"}` (`text` is the round's summary) and
`{"kind":"brief","reason"}`.

`--format text` (the default):
```
3 waiting · round 1 · seq 41
1. question [id k3x9f2] question · server/src/Api/VouchersController.cs:L22 · answer: queued
   Is a voucher of 0 rejected too?
2. reply [id a81bc0] issue (blocking) · server/src/Services/VoucherService.cs:L27-L31
   This still double-counts when the voucher is edited.
3. brief missing
   No brief is set: write one, `rain brief set` it, then `rain brief check`.
```
With nothing waiting it prints `nothing waiting · round 1 · seq 41` (JSON: `"waiting":0,"items":[]`)
and exits **2**, so a script can loop on the exit code; errors exit 1.

## 7. Notes (context for the reviewer, not comments)

Notes explain the change: a **story** note for the whole change (the Brief's fallback card), a
**file** note (under the file header) and **line** notes (inline). They are Markdown, persist in
the session and are **never** part of comment readback. The overview's `notes[]` appear as line
notes with ids `overview:<id>` and author `overview`. A Brief replaces most story notes.
Before adding a line note, read the hunk, nearby comments, existing notes and review threads.
Explain a constraint the reader cannot see there. Leave the code alone if it already explains
why the order matters. Omit speculation and put findings in review threads.

When you publish line notes with `rain note add` or `rain overview set`, read the response's
`warnings` list. Rain compares notes with overlapping notes and discussions on the same side
of the file. Where a code snapshot is available it also checks individual nearby lines. Rain
warns when all the words of the shorter text appear in order in the longer one, ignoring
punctuation and ASCII case. The shorter text must have at least six words. Rain allows one extra
word for every four shared words, up to two extras in all. Check paraphrases yourself.
Warnings leave notes and their discussions intact.

Commands: `rain note add`, `rain note list`, `rain note remove`.

```powershell
& $r note add --session review-ACME-1 --story --title 'Vouchers at checkout' --body '@C:\tmp\story.md'
& $r note add --session review-ACME-1 --file server/src/Services/VoucherService.cs --body 'New service; one `Voucher` row per payment.'
& $r note add --session review-ACME-1 --file server/src/Api/VouchersController.cs --line 22 --body 'RefreshTotal reads stored vouchers. Refreshing before the insert leaves the balance stale until reload.'
& $r note add --session review-ACME-1 --file server/src/Services/AccountService.cs --lines 44-52 --side old --body 'Older clients cache this total until logout, so an incorrect balance can last the whole session.'
& $r note add --session review-ACME-1 --story --replace --body 'Second take on the summary.'
& $r note add --session review-ACME-1 --file server/src/Services/VoucherService.cs --id k7p2qa --body 'Revised wording.'
& $r note add --session review-ACME-1 --json '@C:\tmp\notes.json' --repo server
& $r note list --session review-ACME-1 --format json --file server/src/Services/VoucherService.cs
& $r note list --session review-ACME-1 --story
& $r note remove k7p2qa m1n2o3 --session review-ACME-1
```
- `--author` defaults to `claude`; `--title` optional; `--replace` drops notes of the same kind,
  repo, file and author first; `--id` updates in place; `--json` takes one note or an array.
- HTTP: `POST /api/notes[?repo=][&replace=1]` (body: `{"kind":"story|file|line","filePath"?,
  "position"?,"title"?,"body","author"?}` or an array) →
  `{"changed":true,"count":1,"ids":["k7p2qa"],"notesVersion":5,"success":true,"warnings":[]}`;
  `GET /api/notes[?repo=&filePath=]` → `{"notesVersion","notes":[…]}`;
  `DELETE /api/notes/<id>` → `{"success":true,"id","notesVersion"}`, 404 `Note not found: <id>`,
  409 for `overview:<id>` notes.
- Line notes carry a snapshot and re-anchor like threads; removing a note orphans the comments on
  it (§5.6).

## 8. Point at things

### 8.1 `rain goto`
```powershell
& $r goto server/src/Api/VouchersController.cs:22 --session review-ACME-1
& $r goto src/legacy.cs:7 --side old --session review-ACME-1
& $r goto --thread k3x9f2 --session review-ACME-1
```
`POST /api/goto` `{"path","line"?,"side"?}` or `{"threadId"}` → `{"success":true}`; the status bar
reads `Claude: look at <place>`. 404 `Thread not found: <id>`; 400 `Invalid goto field: line|side`.

### 8.2 `rain highlight` (walkthroughs)
```powershell
& $r highlight server/src/Api/VouchersController.cs:20-27 --caption 'The endpoint' --step 1/4 --session review-ACME-1
& $r highlight src/legacy.cs:7 --side old --session review-ACME-1
```
The reader spotlights the range (the rest dims), scrolls it to the upper third and the status bar
reads `Claude: look at <path>:20-27 · step 1/4 · The endpoint`; moving the cursor ends it.
`POST /api/highlight` `{"path","lines":[a,b],"side"?,"caption"?,"step"?:[i,n]}` → `{"success":true}`;
400 `Invalid highlight field: path|lines|side|step`.

### 8.3 `rain state`
`GET /api/state` → `{"file","line","side","selection"?,"mode","filter","zoomed","reader",
"viewed":[{"key","hash","hunks":[{"id","hash"}]}],"round","place"}` — where the reviewer is and
what they have viewed (hunk-level).

## 9. Lifecycle

- `rain reload` (`POST /api/reload`) → `{"success":true,"version"}`: the window re-runs git and
  triage, keeps the reader on the same text, re-anchors threads and shows
  `Reloaded · 3 moved · 1 addressed? · 2 orphaned`. Call it after you commit a fix. The window also
  watches each repo's HEAD and offers the reload itself.
- `rain close [--timeout 15]` (`POST /api/close`): the window saves and closes; the CLI waits until
  its process is gone (posting it a `WM_CLOSE`, the close button's path, if it is still up after
  2 s) and prints `{"success":true,"pid","port"}`; the lock file goes with it. Exit 1 if it is
  still running after the timeout.
- **Rounds** — `rain review get [--round N] [--format json|text]`: `GET /api/review` →
  `{"round":2,"rounds":[{"n":1,"at","verdict":"approve|request-changes|comment","summary",
  "shas":[{"id","base","target"}],"viewed":[…],"dispositions":[{"thread","disposition"?,"state",
  "dismissReason"?}],"questionsOpen":[],"draftsUnsent":0,"accepted":[{"group","files","reason","at","undone"}]}]}`;
  `GET /api/review/<n>` one round (404 `No review round <n>`). The user finishes a round with
  `Finish review…` (`Shift+F`); a `submitted` event wakes `watch`. `POST /api/review`
  `{"verdict","summary"?,"target"?}` records one from the API (409 when `target` is no longer the
  loaded sha).
- **Log.** A `--background` window logs to `%LOCALAPPDATA%\Rain\logs\<session>-<pid>.log`: when it
  started and why it closed; no closing line means the process was killed.
- Rain keeps answer runner diagnostics under `logs/answers/ask-<session>-<id>.log` in the Rain
  data directory. It retains up to 128 files, 8 MiB total and 14 days of history. The
  [retention policy](architecture/resource-budgets.md) leaves older logs in `logs/` alone.

## 10. Overview and the rest

- `rain overview set <file> --session <id> [--self <repoId>] [--link <repoId>=<url>]` →
  `PUT /api/overview`; `rain overview get` → `GET /api/overview`; `rain overview validate <file>`
  checks a document offline; `rain overview render <file> --out <dir> [--size 1600x1000]` draws
  every graph view to `<dir>\NN-<view title>-<theme>.png` without a window. PNG export needs
  Rune tooling, included in the default debug build. Both release and debug builds can
  validate documents and show the Map. See [preview instructions](../skills/rain/references/overview-guide.md).
- The overview feeds the Map overlay (`m`; Clean style) and upgrades triage risk and `why` for the
  files it rates.
- **Animated diagrams.** An optional top-level `diagrams` object carries up to four documents, each
  in a rain-lab schema (fields: `crates/rain-lab/schema/README.md`): `tour` (schema A) for the
  request / data flow through the layers, `flowchart` (S) for a step-by-step scene of the change,
  `lineage` (B) for schema or data-model changes (PK/FK, a why-note per card), `icicle` (C) for
  performance-sensitive code or a query before/after. The Map shows them first, as animated tabs
  (Space plays, ←/→ step, Home restarts), the first one selected, then the graph's views. Keep each
  compact (tour ≤ 14 entities and ≤ 8 steps, flowchart ≤ 24 shapes and ≤ 12 beats, lineage ≤ 30
  fields, icicle ≤ 40 frames). `overview validate` checks each against its schema and its ids, with
  paths like `diagrams.tour.paths[0].steps[1].from` (`INVALID_DIAGRAM`, `BROKEN_REFERENCE`,
  `DUPLICATE_ID`); an overview without `diagrams` loads as before. Examples:
  `skills/rain/references/overview-guide.md` §7a.
- On the Map's graph views a click selects a node (its pane: files, threads, Comment / Ask); a
  second click opens its first hunk; ✕ or Esc closes the pane until a node is clicked again. Repo ids: the overview `repos[].id` whose `dir` equals the checkout folder name
  (case-insensitive), else the first `dir` the folder name contains, else the folder name.
- `overview get` returns `coverageByRepo` (`review`, `missingReview`, `ignored`, `generated`,
  `uncovered`, `formattingOnly` per repo) and `coverage` for `selfRepo`; `diffLoaded` is false until
  the diff loads.
- Node kinds: `service`, `app`, `module`, `function`, `route`, `job`, `queue`, `datastore`, `cache`, `external`, `ui`, `config`, `test`, `package`, `other`.
- Edge kinds: `call`, `http`, `rpc`, `event`, `queue`, `data`, `dependency`, `render`, `other`.
- `POST /api/comments` (`{"threads":[…],"baseVersion"}`) upserts threads by id and never deletes
  one it wasn't sent (readback leaves out resolved threads and, with `?repo=`, other repos'); use
  `DELETE /api/comments/:id` to remove. With a current `baseVersion` the posted state, kind and
  blocking win; with a stale one they win only when the thread's `updatedAt` is newer, and the ids
  whose stored values were kept come back in `conflicts`. difit's editor route; agents should
  prefer the imports above. A body without `threads` is refused (400).
- `rain version` prints the version.

Versions (counters that only go up): `version` in `health` and the round-2 `events` = the session;
`seq` in typed events and `watch` = the event ring; `version` in the comment routes = thread changes
only (difit's `baseVersion`); `notesVersion` = notes; `version` in `/api/overview` and
`/api/brief` = that document.

## 11. Suggested agent workflow

- Open with `--session <story id>`: a second open reuses the window (`"reused":true`), and every later
  call uses `--session` instead of tracking ports. `rain open --last` resumes.
- After opening: `rain triage` (read groups instead of the whole diff), then `rain brief set` with
  plain language / core logic / intent / how / invariants / not covered / verify and an optional `tour`, then `rain brief check`
  until it prints `nothing to fix`. The story note becomes the Brief.
- Findings: `--kind issue|suggestion|nit|question|praise` (or the `F1 issue (blocking):` prefix);
  `--file-level` and `--pr-level` for findings that are not about a line.
- `rain next` first, whenever you are unsure what you owe the reviewer (on attaching, after a
  compaction or a `"gap":true`, before you say you are done): one call instead of `comment get` +
  `review get` + `brief get` (§6.4). Then `rain watch --since <its seq>`.
- Replace the `comment wait` loop with `rain watch --for agent --kinds reply,ask,state,disposition,submitted`
  held in the background for the whole review; answer every `ask` with `comment reply --thread`
  at once (§6.1) and set presence while working.
- After a fix: commit, `comment set-state <id> addressed --sha <sha>`, `rain reload`. Never resolve
  the user's threads yourself; `comment resolve` no longer deletes.
- `comment get` shows open threads only; use `--all` for history. Read `target` for comments on the
  Brief / Map / notes, and `orphan.snapshot` for threads whose code is gone.
- End: `rain review get` for the verdict, then `rain close`.
- `rain highlight … --step i/n` walks the reviewer through a change; `rain goto` points at one line.

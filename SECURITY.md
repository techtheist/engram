# Security

Engram Alpha is a **local-first, single-user** tool: one daemon per machine,
bound to loopback, holding graph files that live inside your repos. There are
no accounts, no cloud, and no telemetry — the threat model is your own
machine, your browser, and the AI assistants you connect. The graph itself is
sensitive by nature (it is a durable record of your project's reasoning), so
it is treated as data worth protecting, not as a cache.

## Threat model & measures

**Network surface.** The daemon listens only on `127.0.0.1`. The pane,
REST, event stream and both MCP endpoints require one local `Host` header
(`127.0.0.1`, `localhost` or `[::1]`, with an optional port). When a client
sends an `Origin`, the daemon accepts HTTP origins on those hosts and the
VS Code family's `vscode-webview://<id>` origins. It rejects other origins,
including `null` and `http://0.0.0.0`, with HTTP 403 before handlers run.
Native clients such as the MCP bridge may omit `Origin`.

For a VM or VPS, use a private SSH local forward bound to `127.0.0.1`
and open the forwarded local HTTP URL. Keep the remote port private.
The daemon rejects `Forwarded`, nonlocal `X-Forwarded-Host` values and
`X-Forwarded-For` chains containing anything except loopback IP addresses.
An SSH tunnel passes the original request without adding those headers.
Engram has no network authentication. A proxy that rewrites the host and
drops the origin can make remote requests look local.

The pane's API grants CORS access to the same origins. Checking requests
separately matters because [some browser requests need no CORS preflight](https://developer.mozilla.org/en-US/docs/Web/HTTP/Guides/CORS#simple_requests).
All local HTTP ports and matching webviews share this trust. The daemon
cannot identify a particular app or extension from these headers.
The bridge and brief hook discover the core through Engram's daemon files
and check its identity over `/health`.

**Two layers, two protections.** Engram stores your knowledge in two places,
and they are protected differently on purpose:

| | curated graph (`graph.tepin`) | session history (`history.tepin`) |
|---|---|---|
| **Redacted on write** | yes | yes, before sealing |
| **Encrypted at rest** | **optional, off by default** (0.9.0) | **yes, on by default** (XChaCha20-Poly1305) |
| **You can read it** | yes — that is the point | only through the pane/tools |

Since 0.9.0 both layers run the SAME sealing machinery, behind two switches
in the pane's System panel (`~/.engram/settings.json`). Each store records
its actual state **in its own meta**, so the daemon can never disagree with
the file on disk; flipping a switch migrates the whole store with a progress
loader, and a migration killed halfway resumes at the next open.

The curated graph defaults to **redacted but not encrypted**, because it
exists to be inspected: you read it in the pane, you edit it, you delete
from it, and `npx tepindb` can open it. Sealing it is your call — it buys
at-rest protection at the cost of that raw-file inspectability (the pane
still reads everything: the daemon holds the key).

The history layer defaults to **redacted *and* encrypted**, because nobody
curates a transcript. It records raw conversation you never reviewed, in
bulk, so it cannot rely on your judgment the way the graph does and gets a
cipher instead (details below). Recording is opt-in for exactly this reason.

**Secrets in memory.** Engram scrubs note titles, bodies and string custom
fields on write, including imports. It also scrubs history text before
sealing. The redaction pass (`engram-core/src/redact.rs`) has two layers.

1. **Named patterns**, which are what actually catch secrets: PEM private-key
   blocks, AWS access key ids, JWTs, GitHub / Slack / OpenAI-style tokens,
   credentials embedded in URLs, and `key = value` assignments for
   password/token/secret-shaped keys (the value is masked, the key kept so the
   note still reads).
2. **A high-entropy backstop** for opaque tokens with no recognisable shape.

The backstop deliberately does **not** try to be clever. Since 0.8.7 it judges
entropy per separator-delimited *segment* rather than over a whole token,
because the previous whole-token rule masked compound technical identifiers —
model slugs like `cross-encoder/nli-deberta-v3-small`, target triples like
`x86_64-unknown-linux-gnu`, long URLs — and those losses were **permanent and
silent**: the original is never stored anywhere, so a memory system quietly
lost the name of its own model. Real credential material has no
dictionary-shaped parts, so segment-level entropy separates the two cleanly. A
token that carries no separators is judged exactly as before.

That relaxation is affordable precisely because of the split above: the
curated graph is user-visible and user-curated by design, so an
over-aggressive backstop costs real knowledge while buying little, and history
— where content arrives unreviewed and in volume — has encryption underneath
it rather than resting on redaction alone.

Redaction is defense in depth, not a guarantee. The capture skill instructs
assistants never to store secrets in the first place; review the pane, and
treat the graph file like you treat your shell history.

**Data at rest.** Graph stores (`.engram/graph.db` / `graph.tepin`) stay
inside the repo, are git-ignored by `setup` (and checked by `doctor`), and
never leave the machine unless you explicitly export. The curated graph is
protected by OS file permissions (plus full-disk encryption if you run it —
recommended).

**Session history at rest (0.8.4).** The history layer
(`.engram/history.tepin`) records raw assistant conversations, so it gets
more: message and session **text is sealed** — zstd-compressed, then
encrypted with XChaCha20-Poly1305 under a per-machine 256-bit key minted on
first need and stored in the OS keystore (macOS Keychain / Windows credential
store / Linux secret-service), with a `~/.engram/history.key` (0600) fallback (the pre-0.9.0 name, kept — one machine key seals both layers)
for headless machines (`ENGRAM_KEYRING=off` forces the file). Honest scope:

- **Protects**: copied `.tepin` files, backups, stolen disks without FDE,
  other OS users with access only to the files. Losing the key makes
  history and any sealed curated graph unreadable.
- **Does NOT protect** against malware running as your user — it can read the
  keystore exactly like the daemon does. That boundary belongs to the OS.
- **Stays plaintext, by design**: node/edge structure, types, timestamps,
  session ids — and **embedding vectors**. Vectors admit inversion attacks
  that recover the *gist* of a message, not its text; sealing them would
  break vector-first retrieval. Stated here so nobody mistakes the layer for
  more than it is.
- **The keyword index is blind** (0.9.0): BM25 terms on a sealed store are
  keyed HMAC-SHA256 digests, never words — term statistics survive (so
  ranking is bit-identical to plaintext, and history finally has a keyword
  channel at all), while the index holds no vocabulary. Candidate text is
  still decrypted in memory at query time only.
- **What seals** (both layers): titles, bodies, tags, code refs, custom
  field values, edge notes, and the audit journal's before/after images.
  Sealed exports still come out as plaintext — an export is a user gesture.
- Redaction runs on covered fields **before** sealing. It can miss secrets.

**Memory poisoning.** An assistant can be prompt-injected by hostile content
into writing false "knowledge". The trust model limits the blast radius:
assistant writes start provisional and decay unless deliberately confirmed;
look-alike conflicts are queued for human judgment; every mutation lands in
an append-only audit journal with per-session attribution; supersession
archives rather than deletes; hard delete is a user-only gesture. The pane is
the review surface — writes are silent, but never invisible.

**Supply chain.** Cargo.lock records crates.io versions and checksums,
including TepinDB. CI uses locked Rust builds and pins external GitHub
Actions to full commit hashes. Dependency scans cover the Rust workspace,
both Bun lockfiles, VS Code packaging and the JetBrains build and runtime
classpaths. Release drafting, publishing and Pages deployment require them.

New OSV matches and new high or critical JavaScript findings block these
steps. Existing exceptions in `scripts/security/reviewed.json` cover Rust
maintenance notices and deferred build tooling. Critical JavaScript
findings always block. Optional local Python benchmark environments are
outside CI coverage.

Binary self-update downloads only
from this repository's GitHub Releases and verifies the artifact against the
release's published SHA-256 before swapping itself. Cortex models download
over HTTPS from their recorded Hugging Face URLs into `~/.cache/engram/`.

## Known gaps (tracked, in the open)

- **The curated graph is plaintext unless you flip the switch.** 0.9.0 made
  graph sealing available (System panel), but the default stays off for
  inspectability — a store that was never sealed still relies on OS
  permissions and disk encryption (FileVault/LUKS/BitLocker).
- **Deleted history can linger in freed pages.** Hard-deleting a session (or
  wiping the layer) removes the rows, but the storage engine's freed pages
  aren't scrubbed — the same caveat already documented for curated hard
  deletes. Sealed rows reduce this to ciphertext residue.
- **Task text, tags, code refs and edge notes are not redacted.** Keep
  secrets out of these fields, including task progress updates. Task
  titles can appear in the session brief and exports include task bodies.
- **No local authentication.** Any process on your machine can use the API —
  consistent with the single-user local trust model, but stated plainly.
- **Model files are not checksum-pinned.** Unlike the binary self-update,
  cortex model downloads verify HTTPS transport but not a pinned digest;
  adding per-file SHA-256 to the model specs is planned.

## Reporting a vulnerability

Please use GitHub's private vulnerability reporting on this repository.
We'll acknowledge within a few days.

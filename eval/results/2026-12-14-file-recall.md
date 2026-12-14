# File recall in 0.11.3

The baseline (`bf8d157`) and the updated engine read the same snapshot of
322 current, non-stale Engram notes with code references. The snapshot
omitted note text. The replay froze trust at capture time, opened a fresh
session for each file and called `Engine::file_context` with a limit of
three until the first empty response. Duplicate delivery fails the run.
No embedding model participates in this lookup.

| File | Eligible | Exact matches on first read, before → after | Distinct notes delivered, before → after |
| --- | ---: | ---: | ---: |
| `crates/engram-cli/src/setup/hooks.rs` | 18 | 2 → 3 | 12 → 18 |
| `crates/engram-mcp/src/codex.rs` | 2 | 2 → 2 | 2 → 2 |
| `crates/engram-core/src/engine/maintenance.rs` | 7 | 2 → 3 | 7 → 7 |
| `crates/engram-http/src/local.rs` | 2 | 1 → 1 | 2 → 2 |
| `.github/workflows/security.yml` | 3 | 1 → 1 | 3 → 3 |
| `crates/engram-core/src/harvest/codex.rs` | 1 | 1 → 1 | 1 → 1 |

The reported Codex hook decision never appeared for `hooks.rs` on the
baseline. It reached position 10 on the fourth read after the change.
For the MCP adapter it stayed second. For the maintenance module it moved
from seventh to fifth. Trust still breaks ties among exact matches, so a
recent decision can require multiple reads.

## Repeat on a local project

Use the same private JSON snapshot from `GET /projects/{id}/graph` and the
same example on both revisions. Set `FILE_RECALL_TARGET` to a note ID to
track its one-based position. Counts depend on the snapshot.

```sh
cargo run --locked -p engram-eval --example file_recall -- \
  crates/engram-cli/src/setup/hooks.rs crates/engram-mcp/src/codex.rs \
  crates/engram-core/src/engine/maintenance.rs crates/engram-http/src/local.rs \
  .github/workflows/security.yml crates/engram-core/src/harvest/codex.rs \
  < "$SNAPSHOT"
```

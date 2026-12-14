//! Replay a GET /projects/{id}/graph snapshot on stdin, one file per argument.
//! FILE_RECALL_TARGET optionally tracks a known decision. Print counts only.
use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, ensure};
use engram_core::{Engine, FakeEmbedder, Node, SqliteStore, Store, brief_line};

#[derive(serde::Deserialize)]
struct Snapshot {
    nodes: Vec<Node>,
}

fn main() -> Result<()> {
    let snapshot: Snapshot = serde_json::from_reader(std::io::stdin())?;
    let store = SqliteStore::open_in_memory()?;
    for mut node in snapshot.nodes {
        if node.stale || node.valid_until.is_some() || node.code_refs.is_empty() {
            continue;
        }
        // Freeze trust at capture time and make each rendered line unique.
        node.trust_override = Some(node.trust);
        node.title.clone_from(&node.id);
        node.body = None;
        store.upsert_node(&node)?;
    }
    let mut engine = Engine::new(store, Box::<FakeEmbedder>::default());
    let target = std::env::var("FILE_RECALL_TARGET").ok();
    println!("path\teligible\texact_in_first_three\tdelivered\ttarget_position");
    for (index, path) in std::env::args().skip(1).enumerate() {
        let session = index.to_string();
        let hits = engine.match_code_refs(&path, usize::MAX)?;
        let by_line: HashMap<_, _> = hits.iter().map(|n| (brief_line(n), n)).collect();
        let mut seen = HashSet::new();
        let mut exact = 0;
        let mut position = None;
        loop {
            let page = engine.file_context(&[&path], Some(&session), 3)?;
            if page.is_empty() {
                break;
            }
            let lines: Vec<_> = page.lines().skip(1).collect();
            ensure!((1..=3).contains(&lines.len()));
            for line in lines {
                let node = by_line
                    .get(line)
                    .context("unexpected note in file context")?;
                ensure!(seen.insert(&node.id), "repeated delivery");
                if seen.len() <= 3
                    && node
                        .code_refs
                        .iter()
                        .any(|r| r.trim().trim_start_matches("./").trim_end_matches('/') == path)
                {
                    exact += 1;
                }
                if target.as_ref() == Some(&node.id) {
                    position = Some(seen.len());
                }
            }
        }
        println!(
            "{path}\t{}\t{exact}\t{}\t{position:?}",
            hits.len(),
            seen.len()
        );
    }
    Ok(())
}

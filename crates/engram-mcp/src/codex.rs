//! Native Codex hooks. Input can include private shell arguments or an entire
//! patch. Never execute, persist, log or echo it. Only literal paths are useful.
use std::path::{Path, PathBuf};

use crate::{Deserialize, Engram, JsonSchema, json, registry};

#[derive(Deserialize, JsonSchema)]
pub(crate) struct FileEvent {
    session_id: String,
    cwd: String,
    tool_name: String,
    command: String,
}

/// A hook is advisory. A missing project, unsupported command or unavailable
/// graph yields a successful empty hook response. Never rebind the agent's MCP
/// session or fall back to another project's memories.
pub(crate) fn context(server: &Engram, event: FileEvent) -> serde_json::Value {
    let hook = match event.tool_name.as_str() {
        "apply_patch" => "PreToolUse",
        "Bash" => "PostToolUse",
        _ => return json!({}),
    };
    let Some(text) = recall(server, &event).filter(|s| !s.is_empty()) else {
        return json!({});
    };
    json!({"hookSpecificOutput": {"hookEventName": hook, "additionalContext": text}})
}

fn recall(server: &Engram, event: &FileEvent) -> Option<String> {
    if event.session_id.is_empty()
        || event.session_id.len() > 256
        || event.command.len() > 1_048_576
    {
        return None;
    }
    let cwd = registry::selector_path(&event.cwd)?.canonicalize().ok()?;
    let projects = registry::load();
    let project = projects.resolve_root(&cwd)?;
    let root = Path::new(&project.root);
    let paths = file_paths(root, &cwd, &event.tool_name, &event.command);
    let paths: Vec<_> = paths
        .iter()
        .filter(|path| {
            projects
                .resolve_root(&root.join(path))
                .is_some_and(|owner| owner.id == project.id)
        })
        .map(String::as_str)
        .collect();
    if paths.is_empty() {
        return None;
    }
    let engine = server.hub.get(&project.id).ok()?;
    let session = format!("codex:{}", event.session_id);
    server
        .mcp(&engine)
        .file_context(&paths, Some(&session), 3)
        .ok()
}

const MAX_PATHS: usize = 8;

fn file_paths(root: &Path, cwd: &Path, tool: &str, command: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut add = |base: &Path, name: &str| {
        if paths.len() == MAX_PATHS || name.len() > 1024 || name.chars().any(char::is_control) {
            return;
        }
        let path = base.join(name);
        if !path.starts_with(root) {
            return;
        }
        let real = if tool == "apply_patch" {
            // A new file (and its parents) may not exist yet.
            let Some(real) = patch_path(root, &path) else {
                return;
            };
            real
        } else {
            let Ok(real) = path.canonicalize() else {
                return;
            };
            if !real.is_file() {
                return;
            }
            real
        };
        if let Ok(rel) = real.strip_prefix(root)
            && let Some(rel) = rel.to_str()
            && !rel.is_empty()
            && !paths.iter().any(|p| p == rel)
        {
            paths.push(rel.replace(std::path::MAIN_SEPARATOR, "/"));
        }
    };
    if tool == "apply_patch" {
        for line in command.lines() {
            for prefix in [
                "*** Update File: ",
                "*** Add File: ",
                "*** Delete File: ",
                "*** Move to: ",
            ] {
                if let Some(name) = line.strip_prefix(prefix) {
                    add(cwd, name.trim());
                }
            }
        }
    } else if tool == "Bash" {
        read_commands(root, cwd, command, add);
    }
    paths
}

fn patch_path(root: &Path, path: &Path) -> Option<PathBuf> {
    let mut real = root.to_owned();
    for part in path.strip_prefix(root).ok()?.components() {
        use std::path::Component;
        match part {
            Component::Normal(name) => real.push(name),
            Component::ParentDir if real != root => {
                real.pop();
            }
            Component::CurDir => continue,
            _ => return None,
        }
        if real.is_symlink() {
            real = real.canonicalize().ok()?;
            if !real.starts_with(root) {
                return None;
            }
        }
    }
    Some(real)
}

// Split operators before shlex removes quotes. A quoted pipe is a pattern,
// and a quoted '>' is literal. Reject the whole event on active expansion
// or redirection, even if an earlier command looked like a simple read.
fn literal_commands(command: &str) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quote = None;
    let mut chars = command.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            _ if quote == Some(c) => quote = None,
            _ if quote == Some('\'') => {}
            '\\' => {
                chars.next()?;
            }
            // A trailing regex anchor in "pattern$" cannot start expansion.
            '$' if quote == Some('"') && chars.peek().is_some_and(|&(_, c)| c == '"') => {}
            '$' | '`' => return None,
            _ if quote.is_some() => {}
            '\'' | '"' => quote = Some(c),
            '<' | '>' | '(' | ')' | '#' => return None,
            ';' | '\n' | '|' | '&' => {
                let mut end = i + 1;
                if matches!(c, '|' | '&') && chars.next_if(|&(_, next)| next == c).is_some() {
                    end += 1;
                } else if c == '&' {
                    return None;
                }
                if parts.len() < 24 {
                    parts.push(&command[start..i]);
                }
                start = end;
            }
            _ => {}
        }
    }
    if parts.len() < 24 {
        parts.push(&command[start..]);
    }
    quote.is_none().then_some(parts)
}

// Recognize common explicit file reads only. No expansion, shell execution,
// scanning directories, or attempting to infer paths from command output.
fn read_commands(root: &Path, cwd: &Path, command: &str, mut add: impl FnMut(&Path, &str)) {
    if command.len() > 16_384 {
        return;
    }
    let Some(parts) = literal_commands(command) else {
        return;
    };
    let mut base = cwd.to_owned();
    for part in parts {
        let Some(words) = shlex::split(part) else {
            return;
        };
        let Some((name, rest)) = words.split_first() else {
            continue;
        };
        let mut args = rest
            .iter()
            .map(String::as_str)
            .filter(|s| !s.starts_with('-'));
        match name.rsplit('/').next().unwrap_or_default() {
            "cd" => {
                let Some(dir) = args.next() else { return };
                let dir = base.join(dir);
                if !dir.starts_with(root) {
                    return;
                }
                let Ok(dir) = dir.canonicalize() else {
                    return;
                };
                if !dir.starts_with(root) || !dir.is_dir() {
                    return;
                }
                base = dir;
                continue;
            }
            "cat" | "head" | "tail" | "nl" | "bat" | "less" | "more" => {}
            "sed" | "rg" | "grep" => {
                args.next();
            } // script or search pattern
            _ => continue,
        }
        for arg in args.take(16) {
            add(&base, arg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn shell_reads_are_literal_local_and_bounded() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("engram-refs-{}", engram_core::id::new_id()));
        let src = root.join("src");
        fs::create_dir_all(&src).unwrap();
        for name in ["a b.rs", "lib.rs"] {
            fs::write(src.join(name), "").unwrap();
        }
        let read = |cmd| file_paths(&root, &root, "Bash", cmd);
        for cmd in [
            "rg -n '^jobs:$' src/lib.rs",
            r#"rg -n "^jobs:$" src/lib.rs"#,
            "rg -n 'fn .* ->' src/lib.rs",
            r#"grep "<tag>" src/lib.rs"#,
            r#"rg "end\$" src/lib.rs"#,
            "rg '|' src/lib.rs",
            "rg ';' src/lib.rs",
            "rg 'a\nb' src/lib.rs",
        ] {
            assert_eq!(read(cmd), ["src/lib.rs"], "{cmd}");
        }
        assert_eq!(
            read("cat 'src/a b.rs'; sed -n '2,5p' src/lib.rs | head -3"),
            ["src/a b.rs", "src/lib.rs"]
        );
        assert_eq!(
            read("cd src && rg -n 'a b.rs' lib.rs && tail lib.rs"),
            ["src/lib.rs"]
        );
        assert_eq!(
            file_paths(&root, &src, "Bash", "head -n 2 lib.rs"),
            ["src/lib.rs"]
        );
        for cmd in [
            "echo src/lib.rs",
            "rg src/lib.rs",
            "cat src",
            "cat 'src/lib.rs",
            "cat $(echo src/lib.rs)",
            r#"cat "$VARIABLE" src/lib.rs"#,
            r#"rg "`echo pattern`" src/lib.rs"#,
            r#"rg "$(echo pattern)" src/lib.rs"#,
            "cat src/lib.rs > copy",
            "cat < src/lib.rs",
            "cat src/lib.rs; cat $VARIABLE",
            "echo '|' cat src/lib.rs",
            "echo ok # ; cat src/lib.rs",
            "cat src/missing",
        ] {
            assert!(read(cmd).is_empty(), "{cmd}");
        }
        let patch = |s| file_paths(&root, &src, "apply_patch", s);
        assert_eq!(
            patch(
                "*** Begin Patch\n*** Update File: lib.rs\n*** Move to: moved.rs\n+*** Delete File: private.rs\n*** Add File: new/one.rs\n*** Delete File: a b.rs\n*** End Patch"
            ),
            ["src/lib.rs", "src/moved.rs", "src/new/one.rs", "src/a b.rs"]
        );
        assert!(patch("*** Add File: ../../outside").is_empty());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.parent().unwrap(), src.join("out")).unwrap();
            assert!(patch("*** Add File: out/test").is_empty());
        }
        let many = (0..30)
            .map(|n| format!("*** Add File: {n}.rs\n"))
            .collect::<String>();
        assert_eq!(patch(&many).len(), MAX_PATHS);
        fs::remove_dir_all(root).unwrap();
    }
}

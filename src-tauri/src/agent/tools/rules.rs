//! Rule Loading Tool Handler (load_rule)
//! Extracted from agent.rs per ub-mode Clean Code & Command Pattern principles.

use anyhow::{bail, Context, Result};
use crate::agent::ToolContext;

pub async fn execute_load_rule(
    ctx: &ToolContext<'_>,
    args: &serde_json::Value,
) -> Result<String> {
    let repo_root = ctx.repo_root;
    let worktree_dir = ctx.worktree_dir;

    let rule_raw = args
        .get("rule")
        .or_else(|| args.get("name"))
        .and_then(|v| v.as_str())
        .context("Missing required parameter 'rule'")?;

    if rule_raw.contains("..") || rule_raw.contains(':') || rule_raw.starts_with('/') || rule_raw.starts_with('\\') {
        bail!("Invalid rule name '{}': path traversal characters are forbidden", rule_raw);
    }

    let rule_clean = rule_raw.strip_suffix(".md").unwrap_or(rule_raw);
    let role = ctx.role.unwrap_or("general");

    let mut candidates = Vec::new();

    // 1) Worktree overrides take precedence if executing in an isolated worktree
    if worktree_dir != repo_root {
        candidates.push(worktree_dir.join(".cvh").join("agents").join(role).join("rules").join(format!("{}.md", rule_clean)));
        candidates.push(worktree_dir.join(".cvh").join("rules").join(format!("{}.md", rule_clean)));
        candidates.push(worktree_dir.join(".cvh").join("agents").join(role).join("rules").join(rule_raw));
    }

    // 2) repo_root prioritized locations:
    //    a) repo_root/.cvh/agents/<role>/rules/<rule>.md
    //    b) repo_root/.cvh/rules/<rule>.md
    //    c) repo_root/.cvh/agents/<role>/rules/<rule>
    candidates.push(repo_root.join(".cvh").join("agents").join(role).join("rules").join(format!("{}.md", rule_clean)));
    candidates.push(repo_root.join(".cvh").join("rules").join(format!("{}.md", rule_clean)));
    candidates.push(repo_root.join(".cvh").join("agents").join(role).join("rules").join(rule_raw));

    // Global rules subfolders (1 level): .cvh/rules/<folder>/<rule>.md
    let mut global_bases = vec![repo_root.join(".cvh").join("rules")];
    if worktree_dir != repo_root {
        global_bases.insert(0, worktree_dir.join(".cvh").join("rules"));
    }
    for base in &global_bases {
        if base.is_dir() {
            if let Ok(entries) = std::fs::read_dir(base) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        let cand = path.join(format!("{}.md", rule_clean));
                        if !candidates.contains(&cand) {
                            candidates.push(cand);
                        }
                    }
                }
            }
        }
    }

    // Fallback: search across any agents' rules directory in worktree and repo_root
    let mut search_bases = vec![repo_root.join(".cvh").join("agents")];
    if worktree_dir != repo_root {
        search_bases.insert(0, worktree_dir.join(".cvh").join("agents"));
    }
    for agents_base in search_bases {
        if agents_base.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&agents_base) {
                for entry in entries.flatten() {
                    let path = entry.path().join("rules").join(format!("{}.md", rule_clean));
                    if !candidates.contains(&path) {
                        candidates.push(path);
                    }
                }
            }
        }
    }

    let canonical_repo = std::fs::canonicalize(repo_root).ok();
    let canonical_wt = std::fs::canonicalize(worktree_dir).ok();

    let mut content = None;
    for cand in candidates {
        if cand.is_file() {
            if let Ok(canon) = std::fs::canonicalize(&cand) {
                let inside_repo = canonical_repo.as_ref().is_some_and(|r| canon.starts_with(r));
                let inside_wt = canonical_wt.as_ref().is_some_and(|w| canon.starts_with(w));
                if !inside_repo && !inside_wt {
                    continue;
                }
            }
            match tokio::fs::read_to_string(&cand).await {
                Ok(text) => {
                    content = Some(text);
                    break;
                }
                Err(e) => {
                    bail!("Failed to read rule file at {:?}: {}", cand, e);
                }
            }
        }
    }

    if let Some(text) = content {
        Ok(crate::agent::strip_yaml_frontmatter(&text).to_string())
    } else {
        bail!(
            "Rule '{}' not found in .cvh/agents/{}/rules or .cvh/rules",
            rule_raw,
            role
        )
    }
}

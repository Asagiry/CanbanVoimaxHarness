//! Read-only project-root comparison. The core task commands require a real
//! task ID and may repair its worktree metadata; do not fabricate a task.

use cvh_core::data::{DiffFile, TaskGitDiff};
use gpui::{Image, ImageFormat};
use std::{
    collections::BTreeMap,
    path::{Component, Path},
    process::{Output, Stdio},
    sync::Arc,
};
use tokio::process::Command;

pub(super) const IMAGE_LIMIT: u64 = 16 * 1024 * 1024;

fn is_cvh_path(path: &str) -> bool {
    path.split('/').any(|part| {
        let part = part.to_ascii_lowercase();
        matches!(part.as_str(), ".cvh" | "worktrees" | "llm.json") || part.starts_with("harness.db")
    })
}

async fn git(root: &Path, args: &[&str]) -> Result<Output, String> {
    let mut command = Command::new("git");
    command
        .current_dir(root)
        .args(args)
        .stdin(Stdio::null())
        .env("GIT_OPTIONAL_LOCKS", "0")
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    command
        .output()
        .await
        .map_err(|err| format!("Could not run Git: {err}"))
}

fn checked(output: Output, accept_diff_exit: bool) -> Result<Vec<u8>, String> {
    if output.status.success() || (accept_diff_exit && output.status.code() == Some(1)) {
        Ok(output.stdout)
    } else {
        Err(format!(
            "Git: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

pub(super) async fn load(root: &Path) -> Result<TaskGitDiff, String> {
    let branch = checked(
        git(root, &["rev-parse", "--abbrev-ref", "HEAD"]).await?,
        false,
    );
    let has_head = branch.is_ok();
    let branch = match branch {
        Ok(name) => String::from_utf8_lossy(&name).trim().to_owned(),
        Err(_) => {
            let name = checked(
                git(root, &["symbolic-ref", "--short", "HEAD"]).await?,
                false,
            )?;
            format!("{} (unborn)", String::from_utf8_lossy(&name).trim())
        }
    };
    let mut files = BTreeMap::new();
    if has_head {
        let list = checked(
            git(
                root,
                &[
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--name-status",
                    "--no-renames",
                    "--relative",
                    "-z",
                    "HEAD",
                    "--",
                ],
            )
            .await?,
            false,
        )?;
        for fields in list.split(|b| *b == 0).collect::<Vec<_>>().chunks_exact(2) {
            if let Ok(path) = std::str::from_utf8(fields[1])
                && !path.is_empty()
                && !is_cvh_path(path)
            {
                files.insert(
                    path.to_owned(),
                    String::from_utf8_lossy(fields[0]).into_owned(),
                );
            }
        }
    }
    let list = if has_head {
        &["ls-files", "--others", "--exclude-standard", "-z"][..]
    } else {
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ][..]
    };
    for entry in checked(git(root, list).await?, false)?.split(|b| *b == 0) {
        if let Ok(path) = std::str::from_utf8(entry)
            && !path.is_empty()
            && !is_cvh_path(path)
            && (has_head || root.join(path).symlink_metadata().is_ok())
        {
            files.entry(path.to_owned()).or_insert_with(|| "A?".into());
        }
    }
    let mut report = TaskGitDiff {
        files: Vec::new(),
        total_additions: 0,
        total_deletions: 0,
        branch,
    };
    for (path, status) in files {
        let untracked = status == "A?";
        let args = if untracked {
            vec![
                "--literal-pathspecs",
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--no-index",
                "--",
                "/dev/null",
                path.as_str(),
            ]
        } else {
            vec![
                "--literal-pathspecs",
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--no-renames",
                "--relative",
                "HEAD",
                "--",
                path.as_str(),
            ]
        };
        let patch =
            String::from_utf8_lossy(&checked(git(root, &args).await?, untracked)?).into_owned();
        let (additions, deletions) = super::diff_rows::counts(&patch);
        report.total_additions += additions;
        report.total_deletions += deletions;
        let status = if untracked { "A".into() } else { status };
        report.files.push(DiffFile {
            path,
            status,
            additions,
            deletions,
            patch,
        });
    }
    Ok(report)
}

pub(super) type ImageSides = (Option<Arc<Image>>, Option<Arc<Image>>);

pub(super) async fn images(
    root: &Path,
    path: &str,
    format: ImageFormat,
) -> Result<ImageSides, String> {
    if !Path::new(path)
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err("Invalid Git image path.".into());
    }
    let spec = format!("HEAD:./{path}");
    let size = git(root, &["cat-file", "-s", &spec]).await?;
    let previous = if size.status.success() {
        let size: u64 = String::from_utf8_lossy(&size.stdout)
            .trim()
            .parse()
            .map_err(|_| "Invalid Git object size.")?;
        if size > IMAGE_LIMIT {
            return Err("Previous image exceeds the 16 MiB preview limit.".into());
        }
        Some(Arc::new(Image::from_bytes(
            format,
            checked(git(root, &["show", &spec]).await?, false)?,
        )))
    } else {
        None
    };
    let current_path = root.join(path);
    let current = match tokio::fs::symlink_metadata(&current_path).await {
        Ok(meta) if meta.is_file() => {
            let original = tokio::fs::canonicalize(root)
                .await
                .map_err(|err| err.to_string())?;
            let resolved = tokio::fs::canonicalize(&current_path)
                .await
                .map_err(|err| err.to_string())?;
            if !resolved.starts_with(original) {
                return Err("Image is outside this project.".into());
            }
            if meta.len() > IMAGE_LIMIT {
                return Err("Current image exceeds the 16 MiB preview limit.".into());
            }
            Some(Arc::new(Image::from_bytes(
                format,
                tokio::fs::read(resolved)
                    .await
                    .map_err(|err| err.to_string())?,
            )))
        }
        Ok(_) => None,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(err.to_string()),
    };
    Ok((previous, current))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Repo(PathBuf);

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn reports_committed_baseline_untracked_files_and_local_image_bytes() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time")
            .as_nanos();
        let repo = Repo(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("project-diff-{}-{nonce}", std::process::id())),
        );
        let root = &repo.0;
        std::fs::create_dir_all(root).expect("repo directory");
        checked(
            git(root, &["init", "--template="]).await.expect("git"),
            false,
        )
        .expect("init");
        std::fs::write(root.join("tracked.txt"), "old\n").expect("tracked fixture");
        std::fs::write(root.join("image.png"), [1_u8, 2, 3]).expect("image fixture");
        checked(
            git(root, &["add", "--", "tracked.txt", "image.png"])
                .await
                .expect("git"),
            false,
        )
        .expect("add");
        let initial = load(root).await.expect("unborn diff");
        assert_eq!(initial.files.len(), 2);
        checked(
            git(
                root,
                &[
                    "-c",
                    "user.name=CVH Test",
                    "-c",
                    "user.email=cvh@example.test",
                    "-c",
                    "core.hooksPath=.git/no-hooks",
                    "-c",
                    "commit.gpgsign=false",
                    "commit",
                    "-m",
                    "fixture",
                ],
            )
            .await
            .expect("git"),
            false,
        )
        .expect("commit");
        std::fs::write(root.join("tracked.txt"), "changed\n").expect("edited fixture");
        std::fs::remove_file(root.join("image.png")).expect("deleted fixture");
        std::fs::write(root.join("new file.txt"), "untracked\n").expect("untracked fixture");
        std::fs::create_dir(root.join(".cvh")).expect("config dir");
        std::fs::write(root.join(".cvh/llm.json"), "{}").expect("excluded fixture");
        let report = load(root).await.expect("project diff");
        assert_eq!(
            report
                .files
                .iter()
                .map(|f| f.path.as_str())
                .collect::<Vec<_>>(),
            ["image.png", "new file.txt", "tracked.txt"]
        );
        assert_eq!(
            (report.files[2].additions, report.files[2].deletions),
            (1, 1)
        );
        let (before, after) = images(root, "image.png", ImageFormat::Png)
            .await
            .expect("image diff");
        assert_eq!(before.expect("deleted old side").bytes, [1, 2, 3]);
        assert!(after.is_none());
    }
}

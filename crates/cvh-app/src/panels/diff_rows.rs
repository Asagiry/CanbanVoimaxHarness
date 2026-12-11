use gpui::SharedString;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Context,
    Add,
    Delete,
    Header,
}

#[derive(Clone)]
pub(super) struct Line {
    pub kind: Kind,
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: SharedString,
}

pub(super) enum Split {
    Both(Line),
    Pair(Option<Line>, Option<Line>),
}

fn hunk(line: &str) -> Option<(usize, usize, usize, usize)> {
    fn range(field: &str, prefix: char) -> Option<(usize, usize)> {
        let field = field.strip_prefix(prefix)?;
        let (start, count) = field.split_once(',').unwrap_or((field, "1"));
        Some((start.parse().ok()?, count.parse().ok()?))
    }
    let mut fields = line.strip_prefix("@@ ")?.split_whitespace();
    let (old, old_count) = range(fields.next()?, '-')?;
    let (new, new_count) = range(fields.next()?, '+')?;
    (fields.next()? == "@@").then_some((old, new, old_count, new_count))
}

fn parse(patch: &str) -> impl Iterator<Item = (Kind, Option<usize>, Option<usize>, &str)> {
    let (mut old, mut new, mut old_count, mut new_count) = (0, 0, 0, 0);
    patch.lines().map(move |line| {
        if let Some(header) = hunk(line) {
            (old, new, old_count, new_count) = header;
            return (Kind::Header, None, None, line);
        }
        if old_count > 0
            && let Some(text) = line.strip_prefix('-')
        {
            old += 1;
            old_count -= 1;
            return (Kind::Delete, Some(old - 1), None, text);
        }
        if new_count > 0
            && let Some(text) = line.strip_prefix('+')
        {
            new += 1;
            new_count -= 1;
            return (Kind::Add, None, Some(new - 1), text);
        }
        if old_count > 0
            && new_count > 0
            && let Some(text) = line.strip_prefix(' ')
        {
            old += 1;
            new += 1;
            old_count -= 1;
            new_count -= 1;
            return (Kind::Context, Some(old - 1), Some(new - 1), text);
        }
        (Kind::Header, None, None, line)
    })
}

pub(super) fn counts(patch: &str) -> (usize, usize) {
    parse(patch).fold((0, 0), |(added, deleted), (kind, ..)| {
        (
            added + usize::from(kind == Kind::Add),
            deleted + usize::from(kind == Kind::Delete),
        )
    })
}

pub(super) fn rows(patch: &str) -> (Vec<Line>, Vec<Split>) {
    let unified: Vec<_> = parse(patch)
        .map(|(kind, old, new, text)| Line {
            kind,
            old,
            new,
            text: SharedString::from(text.to_owned()),
        })
        .collect();
    let mut split = Vec::new();
    let mut lines = unified.iter().peekable();
    while let Some(line) = lines.next() {
        match line.kind {
            Kind::Add | Kind::Delete => {
                let mut removed = Vec::new();
                let mut added = Vec::new();
                let mut push = |line: &Line| match line.kind {
                    Kind::Add => added.push(line.clone()),
                    Kind::Delete => removed.push(line.clone()),
                    _ => {}
                };
                push(line);
                while let Some(next) =
                    lines.next_if(|line| matches!(line.kind, Kind::Add | Kind::Delete))
                {
                    push(next);
                }
                let len = removed.len().max(added.len());
                let (mut left, mut right) = (removed.into_iter(), added.into_iter());
                split.extend((0..len).map(|_| Split::Pair(left.next(), right.next())));
            }
            Kind::Header => split.push(Split::Both(line.clone())),
            Kind::Context => split.push(Split::Pair(Some(line.clone()), Some(line.clone()))),
        }
    }
    (unified, split)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hunks_and_pairs_replacement_lines_without_confusing_git_headers() {
        let patch = "--- a/file\n+++ b/file\n@@ -2,2 +2,3 @@\n context\n--- old\n+++ new\n+extra\n";
        assert_eq!(counts(patch), (2, 1));
        let (unified, split) = rows(patch);
        assert_eq!(unified[3].new, Some(2));
        assert_eq!(unified[4].text.as_str(), "-- old");
        assert!(
            matches!(&split[4], Split::Pair(Some(old), Some(new)) if old.old == Some(3) && new.new == Some(3))
        );
        assert!(matches!(&split[5], Split::Pair(None, Some(new)) if new.new == Some(4)));
    }

    #[test]
    fn handles_new_files_and_missing_terminal_newline() {
        let patch = "@@ -0,0 +1 @@\n+text\n\\ No newline at end of file";
        let (lines, _) = rows(patch);
        assert_eq!(counts(patch), (1, 0));
        assert_eq!(lines[1].new, Some(1));
        assert!(lines[2].kind == Kind::Header);
    }
}

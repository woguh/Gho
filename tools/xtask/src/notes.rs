//! English release notes. Shared by the build tool and Gho's What's new page.

pub(crate) const CHANGELOG_FILE: &str = "CHANGELOG.md";

/// Changelog heading over what the next version will bring; a release renames it.
pub(crate) const UNRELEASED: &str = "Unreleased";

/// One version in a changelog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Release {
    pub(crate) version: String,
    pub(crate) date: Option<String>,
    pub(crate) blocks: Vec<Block>,
}

/// A piece of a version's notes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Block {
    /// `### Features`
    Heading(String),
    /// `- item`, continuation lines joined
    Item(String),
    /// Any other paragraph
    Text(String),
}

/// The versions in a changelog, newest first as written: `## 0.3.0 (2026-11-13)` sections.
pub(crate) fn parse_changelog(md: &str) -> Vec<Release> {
    let md = md.replace("\r\n", "\n");
    let mut out = Vec::new();
    for part in md.split("\n## ").skip(1) {
        let (head, body) = part.split_once('\n').unwrap_or((part, ""));
        let (version, date) = match head.split_once(" (") {
            Some((v, d)) => (v.trim(), Some(d.trim_end_matches(')').trim().to_string())),
            None => (head.trim(), None),
        };
        out.push(Release {
            version: version.to_string(),
            date,
            blocks: parse_blocks(body),
        });
    }
    out
}

/// Headings, items and paragraphs of a notes body (a changelog section or a GitHub release).
pub(crate) fn parse_blocks(body: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    // Whether the last block can take a continuation line.
    let mut open = false;
    for line in body.replace("\r\n", "\n").lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            open = false;
            continue;
        }
        if let Some(h) = trimmed.strip_prefix("### ") {
            out.push(Block::Heading(h.trim().to_string()));
            open = false;
        } else if let Some(item) = trimmed.strip_prefix("- ") {
            out.push(Block::Item(item.trim().to_string()));
            open = true;
        } else if open && let Some(Block::Item(text) | Block::Text(text)) = out.last_mut() {
            join(text, trimmed);
        } else {
            out.push(Block::Text(trimmed.to_string()));
            open = true;
        }
    }
    out
}

/// Appends a wrapped line: a space between words, nothing between CJK characters.
fn join(text: &mut String, line: &str) {
    let ascii_edge = text.chars().last().is_some_and(|c| c.is_ascii())
        || line.starts_with(|c: char| c.is_ascii());
    if ascii_edge {
        text.push(' ');
    }
    text.push_str(line);
}

/// Markdown inline markup dropped for display: `**bold**`, `` `code` `` and `[text](url)`.
pub(crate) fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after
            .split_once("](")
            .and_then(|(label, tail)| tail.find(')').map(|close| (label, &tail[close + 1..])))
        {
            Some((label, tail)) if !label.contains('[') => {
                out.push_str(label);
                rest = tail;
            }
            _ => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "")
}

/// `0.3.0`, `0.4.0-rc.1` -> `((0, 3, 0), stable?)`.
pub(crate) fn triple(version: &str) -> Option<((u64, u64, u64), bool)> {
    let (base, pre) = match version.split_once('-') {
        Some((b, _)) => (b, true),
        None => (version, false),
    };
    let mut parts = base.trim().split('.').map(|p| p.parse::<u64>().ok());
    let t = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some((t, !pre))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a failing test should stop right there")]
mod tests {
    use super::*;

    #[test]
    fn changelogs_read_back_as_versions_and_blocks() {
        let md = "# Changelog\n\nIntro.\n\n## 0.3.0 (2026-11-13)\n\n### Features\n\n- One\n- Two\n  wrapped\n\n## 0.1.0\n\nFirst release.\n\n- **Bold** item\n";
        let releases = parse_changelog(md);
        assert_eq!(releases.len(), 2);
        assert_eq!(releases[0].version, "0.3.0");
        assert_eq!(releases[0].date.as_deref(), Some("2026-11-13"));
        assert_eq!(
            releases[0].blocks,
            [
                Block::Heading("Features".into()),
                Block::Item("One".into()),
                Block::Item("Two wrapped".into()),
            ]
        );
        assert_eq!(releases[1].date, None);
        assert_eq!(
            releases[1].blocks,
            [
                Block::Text("First release.".into()),
                Block::Item("**Bold** item".into()),
            ]
        );
    }

    #[test]
    fn wrapped_english_lines_join_with_a_space() {
        let blocks = parse_blocks("- First\n  second\n- word\n  next");
        assert_eq!(
            blocks,
            [
                Block::Item("First second".into()),
                Block::Item("word next".into())
            ]
        );
    }

    #[test]
    fn markup_is_dropped_for_display() {
        assert_eq!(
            plain("**Never freezes.** Run `arke --uninstall`"),
            "Never freezes. Run arke --uninstall"
        );
        assert_eq!(
            plain("[gho.exe](https://example.com/x) · [b](u)"),
            "gho.exe · b"
        );
        assert_eq!(plain("a [bracket] stays"), "a [bracket] stays");
    }

    #[test]
    fn versions_compare_by_triple_and_prerelease() {
        assert_eq!(triple("0.3.0"), Some(((0, 3, 0), true)));
        assert_eq!(triple("0.4.0-rc.1"), Some(((0, 4, 0), false)));
        assert_eq!(triple("0.4"), None);
        assert_eq!(triple("x.y.z"), None);
    }

    /// The English changelog is readable and contains releases.
    #[test]
    fn the_changelog_in_the_repo_parses() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let english = std::fs::read_to_string(root.join(CHANGELOG_FILE)).unwrap();
        assert!(!parse_changelog(&english).is_empty());
    }
}

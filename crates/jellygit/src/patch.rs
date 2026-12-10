//! A file's diff as patch text, for gpui-kit's diff view to read.
//!
//! The worker hands back lines already split into context, added and removed,
//! with a `@@` row wherever unchanged lines were skipped. The view wants a
//! unified diff, which is close to a straight transcription — except that its
//! parser holds each `@@` header's line counts to the lines that follow, so
//! those are counted here from the lines themselves rather than trusted.
//! Only the function name after the second `@@` is kept from the header.

use std::fmt::Write as _;

use jg_git::{DiffLine, FileDiff};

/// `diff` of the file at `path`, as a unified diff.
pub fn text(path: &str, diff: &FileDiff) -> String {
    let mut out = format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n");
    // A section is the run of lines up to the next `@@`; a diff whose first
    // line is not a header still gets one.
    let mut start = 0;
    while start < diff.lines.len() {
        let section = match &diff.lines[start] {
            DiffLine::Hunk(header) => {
                start += 1;
                header
                    .splitn(3, "@@")
                    .nth(2)
                    .map(str::trim_end)
                    .unwrap_or_default()
            }
            _ => "",
        };
        let end = diff.lines[start..]
            .iter()
            .position(|l| matches!(l, DiffLine::Hunk(_)))
            .map_or(diff.lines.len(), |n| start + n);
        hunk(&mut out, section, &diff.lines[start..end]);
        start = end;
    }
    out
}

fn hunk(out: &mut String, section: &str, lines: &[DiffLine]) {
    if lines.is_empty() {
        return;
    }
    // Where each side starts: its first line's number, or for a side with no
    // lines here, one before the other side's place — git's convention.
    let old_start = lines.iter().find_map(|l| match l {
        DiffLine::Context { old, .. } | DiffLine::Removed { old, .. } => Some(*old),
        _ => None,
    });
    let new_start = lines.iter().find_map(|l| match l {
        DiffLine::Context { new, .. } | DiffLine::Added { new, .. } => Some(*new),
        _ => None,
    });
    let old_len = lines
        .iter()
        .filter(|l| matches!(l, DiffLine::Context { .. } | DiffLine::Removed { .. }))
        .count();
    let new_len = lines
        .iter()
        .filter(|l| matches!(l, DiffLine::Context { .. } | DiffLine::Added { .. }))
        .count();
    let old_start = old_start.unwrap_or(new_start.unwrap_or(1).saturating_sub(1));
    let new_start = new_start.unwrap_or(old_start.saturating_sub(1));

    let _ = writeln!(
        out,
        "@@ -{old_start},{old_len} +{new_start},{new_len} @@{section}"
    );
    for line in lines {
        let (sign, text) = match line {
            DiffLine::Context { text, .. } => (' ', text),
            DiffLine::Added { text, .. } => ('+', text),
            DiffLine::Removed { text, .. } => ('-', text),
            DiffLine::Hunk(_) => continue,
        };
        out.push(sign);
        out.push_str(text);
        out.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::diff::DiffFile;

    fn ctx(old: u32, new: u32, text: &str) -> DiffLine {
        DiffLine::Context {
            old,
            new,
            text: text.to_owned(),
        }
    }

    fn add(new: u32, text: &str) -> DiffLine {
        DiffLine::Added {
            new,
            text: text.to_owned(),
        }
    }

    fn del(old: u32, text: &str) -> DiffLine {
        DiffLine::Removed {
            old,
            text: text.to_owned(),
        }
    }

    fn diff(lines: Vec<DiffLine>) -> FileDiff {
        FileDiff {
            lines,
            binary: false,
        }
    }

    #[test]
    fn a_header_is_counted_from_the_lines_and_keeps_its_function_name() {
        let d = diff(vec![
            // Counts deliberately wrong: they are not what the text says.
            DiffLine::Hunk("@@ -9,9 +9,9 @@ fn main()".to_owned()),
            ctx(10, 10, "a"),
            del(11, "b"),
            add(11, "c"),
            add(12, "d"),
            ctx(12, 13, "e"),
        ]);
        let t = text("src/x.rs", &d);
        assert!(t.contains("@@ -10,3 +10,4 @@ fn main()\n"), "{t}");
        assert!(t.ends_with(" a\n-b\n+c\n+d\n e\n"), "{t}");
    }

    #[test]
    fn a_new_file_starts_its_old_side_at_zero() {
        let d = diff(vec![add(1, "one"), add(2, "two")]);
        assert!(text("new.txt", &d).contains("@@ -0,0 +1,2 @@\n"));
    }

    #[test]
    fn a_deleted_file_starts_its_new_side_at_zero() {
        let d = diff(vec![del(1, "one")]);
        assert!(text("gone.txt", &d).contains("@@ -1,1 +0,0 @@\n"));
    }

    /// The point of the exercise: what comes out is something the view reads,
    /// and reads as one file.
    #[test]
    fn the_diff_view_reads_it() {
        let d = diff(vec![
            DiffLine::Hunk("@@ -1,2 +1,2 @@".to_owned()),
            ctx(1, 1, "keep"),
            del(2, "old"),
            add(2, "new"),
            DiffLine::Hunk("@@ -40,1 +40,2 @@ impl Thing".to_owned()),
            ctx(40, 40, "x"),
            add(41, "y"),
        ]);
        let files = DiffFile::parse(&text("a/b.rs", &d)).expect("a valid patch");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path().as_ref(), "a/b.rs");
    }
}

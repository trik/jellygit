//! Staging part of a file: hunk by hunk, or line by line.
//!
//! The patch is git's own. `git diff` prints it, this module splits it into
//! hunks, the user chooses among them, and the chosen parts are reassembled and
//! fed back to `git apply --cached`. Building the patch out of [`FileDiff`]
//! instead would mean inventing the parts that type throws away — the `index`
//! line, `\ No newline at end of file`, rename headers — and a patch git printed
//! is a patch git will accept.
//!
//! [`FileDiff`]: crate::FileDiff

use crate::{Error, Repo};

/// What a line does to the file, as its leading character says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchLineKind {
    Context,
    Added,
    Removed,
    /// `\ No newline at end of file`. Belongs to the line above it and is never
    /// chosen on its own.
    NoNewline,
}

/// One line of a hunk body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchLine {
    pub kind: PatchLineKind,
    /// The line without its leading sign, and without its line ending.
    pub text: String,
    /// Where the line sits on each side, 1-based, for a gutter to print.
    pub old: Option<u32>,
    pub new: Option<u32>,
}

impl PatchLine {
    /// Whether this line is something the user can choose. Context is carried
    /// either way and the no-newline marker follows its line.
    pub fn is_change(&self) -> bool {
        matches!(self.kind, PatchLineKind::Added | PatchLineKind::Removed)
    }
}

/// One `@@ … @@` hunk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchHunk {
    /// Where the hunk starts on each side, from its header.
    pub old_start: u32,
    pub new_start: u32,
    /// The text after the closing `@@`, which git fills with the enclosing
    /// function where it can work one out.
    pub section: String,
    pub lines: Vec<PatchLine>,
}

impl PatchHunk {
    /// How many lines in this hunk the user can choose between.
    pub fn changes(&self) -> usize {
        self.lines.iter().filter(|l| l.is_change()).count()
    }

    /// Whether this hunk's changes can be taken one at a time.
    ///
    /// A hunk carrying `\ No newline at end of file` against a changed line
    /// cannot: taking one half of that change would leave the file's last line
    /// both ending the file and being followed by another, and there is no
    /// patch that says that. Such a hunk is all or nothing.
    pub fn divisible(&self) -> bool {
        !self
            .lines
            .windows(2)
            .any(|w| w[1].kind == PatchLineKind::NoNewline && w[0].is_change())
    }
}

/// A single file's diff, split up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Patch {
    /// Everything before the first `@@`: `diff --git`, the mode, `index`,
    /// rename lines and the `---`/`+++` pair. Reused verbatim, because every
    /// one of those lines is something `git apply` reads.
    pub preamble: Vec<String>,
    pub hunks: Vec<PatchHunk>,
    /// Set when git said the file is binary, in which case there is nothing to
    /// choose between and the whole file is the only offer worth making.
    pub binary: bool,
}

/// Which of a hunk's changes to act on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Chosen {
    #[default]
    Nothing,
    /// Every change in the hunk.
    Whole,
    /// Only these lines, indexed into the hunk's `lines`.
    Lines(Vec<usize>),
}

impl Chosen {
    fn wants(&self, line: usize) -> bool {
        match self {
            Chosen::Nothing => false,
            Chosen::Whole => true,
            Chosen::Lines(lines) => lines.contains(&line),
        }
    }

    fn is_nothing(&self) -> bool {
        match self {
            Chosen::Nothing => true,
            Chosen::Whole => false,
            Chosen::Lines(lines) => lines.is_empty(),
        }
    }
}

/// Which way the rebuilt patch will be applied.
///
/// This decides what happens to a change the user did *not* choose, and the two
/// are mirror images: whichever side the index is on has to be left intact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    /// Staging. The index is the old side, so an unchosen removal stays as
    /// context and an unchosen addition is dropped.
    Forward,
    /// Unstaging, applied in reverse. The index is the new side, so an unchosen
    /// addition stays as context and an unchosen removal is dropped.
    Reverse,
}

impl Patch {
    /// Split what `git diff` printed for a single file.
    pub fn parse(text: &str) -> Self {
        let mut patch = Patch::default();
        let mut lines = text.lines().peekable();

        // Everything up to the first hunk header is preamble. A binary file has
        // no hunk headers at all, just git saying so.
        for line in lines.by_ref() {
            if line.starts_with("@@") {
                patch.hunks.push(header(line));
                break;
            }
            if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
                patch.binary = true;
            }
            patch.preamble.push(line.to_owned());
        }

        for line in lines {
            if line.starts_with("@@") {
                patch.hunks.push(header(line));
                continue;
            }
            let Some(hunk) = patch.hunks.last_mut() else {
                continue;
            };

            // A hunk body line is its sign then its text. An empty line is a
            // context line whose trailing space git dropped.
            let (kind, text) = match line.as_bytes().first() {
                Some(b'+') => (PatchLineKind::Added, &line[1..]),
                Some(b'-') => (PatchLineKind::Removed, &line[1..]),
                Some(b'\\') => (PatchLineKind::NoNewline, &line[1..]),
                Some(b' ') => (PatchLineKind::Context, &line[1..]),
                _ => (PatchLineKind::Context, line),
            };

            let (old, new) = match kind {
                PatchLineKind::Context => (Some(hunk.old_next()), Some(hunk.new_next())),
                PatchLineKind::Removed => (Some(hunk.old_next()), None),
                PatchLineKind::Added => (None, Some(hunk.new_next())),
                PatchLineKind::NoNewline => (None, None),
            };
            hunk.lines.push(PatchLine {
                kind,
                text: text.to_owned(),
                old,
                new,
            });
        }

        if patch.binary {
            patch.hunks.clear();
        }
        patch
    }

    /// Rebuild the patch with only what was chosen, ready for `git apply`.
    ///
    /// `chosen` runs parallel to `hunks`; a shorter list leaves the rest alone.
    /// `None` when nothing was chosen, so a caller can tell "the user picked
    /// nothing" from "git refused".
    fn build(&self, chosen: &[Chosen], direction: Direction) -> Option<String> {
        if self.binary || chosen.iter().all(Chosen::is_nothing) {
            return None;
        }

        let mut out: Vec<String> = self.preamble.clone();
        // A hunk that adds or removes fewer lines than the one before it shifts
        // everything after it. Only the hunks actually included count.
        let mut drift: i64 = 0;

        for (hunk, chosen) in self.hunks.iter().zip(chosen) {
            if chosen.is_nothing() {
                continue;
            }
            let Some((body, old_count, new_count)) = hunk.rebuild(chosen, direction) else {
                continue;
            };

            let new_start = (hunk.old_start as i64 + drift).max(0) as u32;
            drift += new_count as i64 - old_count as i64;

            out.push(format!(
                "@@ -{} +{} @@{}",
                span(hunk.old_start, old_count),
                span(new_start, new_count),
                hunk.section,
            ));
            out.extend(body);
        }

        // Preamble but no hunks: every chosen hunk turned out to hold nothing.
        if out.len() <= self.preamble.len() {
            return None;
        }

        let mut text = out.join("\n");
        text.push('\n');
        Some(text)
    }
}

impl PatchHunk {
    fn old_next(&self) -> u32 {
        self.old_start + self.lines.iter().filter(|l| l.old.is_some()).count() as u32
    }

    fn new_next(&self) -> u32 {
        self.new_start + self.lines.iter().filter(|l| l.new.is_some()).count() as u32
    }

    /// This hunk with the unchosen changes taken out, and the line counts the
    /// result needs. `None` if nothing of substance survived.
    fn rebuild(&self, chosen: &Chosen, direction: Direction) -> Option<(Vec<String>, u32, u32)> {
        // Asking for part of a hunk that cannot be divided gets the whole of
        // it. The UI does not offer the choice, so this only catches a caller
        // that ignored `divisible`; producing an unapplyable patch instead
        // would fail later and further from the cause.
        let chosen = &match chosen {
            Chosen::Lines(_) if !self.divisible() => Chosen::Whole,
            other => other.clone(),
        };
        let mut body: Vec<String> = Vec::with_capacity(self.lines.len());
        let (mut old_count, mut new_count) = (0, 0);
        let mut changed = false;

        for (i, line) in self.lines.iter().enumerate() {
            // The marker belongs to the line above it, and lives or dies with
            // it: keeping it after a dropped line would truncate the file, and
            // dropping it after a kept one would invent a newline.
            if line.kind == PatchLineKind::NoNewline {
                if body.last().is_some() {
                    body.push(format!("\\{}", line.text));
                }
                continue;
            }

            // A change the user did not pick has to leave the index exactly as
            // it is: on the side the index is on it stays as context, on the
            // other side it never happened.
            let sign = match (line.kind, chosen.wants(i), direction) {
                (PatchLineKind::Context, _, _) => ' ',
                (PatchLineKind::Added, true, _) => '+',
                (PatchLineKind::Removed, true, _) => '-',
                (PatchLineKind::Added, false, Direction::Reverse)
                | (PatchLineKind::Removed, false, Direction::Forward) => ' ',
                (PatchLineKind::Added, false, Direction::Forward)
                | (PatchLineKind::Removed, false, Direction::Reverse) => continue,
                (PatchLineKind::NoNewline, _, _) => unreachable!("handled above"),
            };

            changed |= sign != ' ';
            match sign {
                '+' => new_count += 1,
                '-' => old_count += 1,
                _ => {
                    old_count += 1;
                    new_count += 1;
                }
            }
            body.push(format!("{sign}{}", line.text));
        }

        changed.then_some((body, old_count, new_count))
    }
}

/// `start,count`, or bare `start` where git omits a count of one.
fn span(start: u32, count: u32) -> String {
    if count == 1 {
        start.to_string()
    } else {
        // A zero-length side is written as the line *before* the gap.
        format!("{},{count}", if count == 0 { start - 1 } else { start })
    }
}

/// Read `@@ -a,b +c,d @@ section` into an empty hunk.
fn header(line: &str) -> PatchHunk {
    let mut parts = line.splitn(3, "@@");
    let ranges = parts.nth(1).unwrap_or_default();
    let section = parts.next().unwrap_or_default().to_owned();

    let start = |side: &str| -> u32 {
        side.trim_start_matches(['-', '+'])
            .split(',')
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or(1)
    };
    let mut sides = ranges.split_whitespace();

    PatchHunk {
        old_start: sides.next().map(start).unwrap_or(1),
        new_start: sides.next().map(start).unwrap_or(1),
        section,
        lines: Vec::new(),
    }
}

impl Repo {
    /// What `path` has changed, as a patch that can be applied piece by piece.
    ///
    /// `staged` picks the side: `HEAD` against the index, or the index against
    /// the file on disk. An untracked file has no diff to take apart — there is
    /// nothing in the index to patch against — so it comes back empty and has
    /// to be staged whole.
    pub fn patch(&self, path: &str, staged: bool) -> Result<Patch, Error> {
        let mut args = vec![
            "diff".to_owned(),
            // The patch is going straight back into `git apply`, so it has to
            // be the real content: no external driver, no textconv, no colour.
            "--no-ext-diff".to_owned(),
            "--no-textconv".to_owned(),
            "--no-color".to_owned(),
            format!("-U{}", self.options().diff_context),
        ];
        if staged {
            args.push("--cached".to_owned());
        }
        args.push("--".to_owned());
        args.push(crate::work::pathspec(path));

        let mut patch = Patch::parse(&self.git(&args)?);
        self.name_sections(&mut patch, path, staged);
        Ok(patch)
    }

    /// Put the enclosing function in each hunk's header, in place of git's
    /// guess at it — see [`crate::funcname`].
    ///
    /// Read from the new side, which for both halves of the screen is in reach
    /// without running git: the index, or the file on disk. Where it cannot be
    /// read — the file is gone — git's own guess stays.
    fn name_sections(&self, patch: &mut Patch, path: &str, staged: bool) {
        if patch.binary || patch.hunks.is_empty() {
            return;
        }
        let bytes = if staged {
            self.index_blob(path).ok().flatten()
        } else {
            self.workdir()
                .and_then(|dir| std::fs::read(dir.join(path)).ok())
        };
        let Some(bytes) = bytes else { return };
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<&str> = text.lines().collect();

        for hunk in &mut patch.hunks {
            let start = hunk.new_start.saturating_sub(1) as usize;
            hunk.section = crate::funcname::enclosing(path, &lines, start)
                .map(|name| format!(" {name}"))
                .unwrap_or_default();
        }
    }

    /// Stage the chosen parts of a working-tree patch. `false` if nothing was
    /// chosen, in which case nothing ran.
    pub fn stage_hunks(&self, patch: &Patch, chosen: &[Chosen]) -> Result<bool, Error> {
        self.apply(patch, chosen, Direction::Forward)
    }

    /// Take the chosen parts of a staged patch back out of the index.
    pub fn unstage_hunks(&self, patch: &Patch, chosen: &[Chosen]) -> Result<bool, Error> {
        self.apply(patch, chosen, Direction::Reverse)
    }

    fn apply(&self, patch: &Patch, chosen: &[Chosen], how: Direction) -> Result<bool, Error> {
        let Some(text) = patch.build(chosen, how) else {
            return Ok(false);
        };

        // `--cached` so only the index moves: the file on disk is what the user
        // is looking at, and staging has never been a reason to rewrite it.
        let mut args = vec!["apply", "--cached", "--unidiff-zero"];
        if how == Direction::Reverse {
            args.push("--reverse");
        }
        args.push("-");
        self.git_stdin(&args, text.as_bytes())?;

        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_HUNKS: &str = "\
diff --git a/n.txt b/n.txt
index 1111111..2222222 100644
--- a/n.txt
+++ b/n.txt
@@ -1,3 +1,3 @@ fn top()
-one
+ONE
 two
 three
@@ -8,3 +8,3 @@
 eight
-nine
+NINE
 ten
";

    fn parsed() -> Patch {
        Patch::parse(TWO_HUNKS)
    }

    #[test]
    fn a_hunk_header_gives_up_both_starts_and_its_section() {
        let patch = parsed();

        assert_eq!(patch.hunks.len(), 2);
        assert_eq!(patch.hunks[0].old_start, 1);
        assert_eq!(patch.hunks[0].new_start, 1);
        assert_eq!(patch.hunks[0].section, " fn top()");
        assert_eq!(patch.hunks[1].old_start, 8);
    }

    #[test]
    fn the_preamble_is_kept_whole() {
        assert_eq!(
            parsed().preamble,
            [
                "diff --git a/n.txt b/n.txt",
                "index 1111111..2222222 100644",
                "--- a/n.txt",
                "+++ b/n.txt",
            ]
        );
    }

    #[test]
    fn lines_are_numbered_down_each_side() {
        let patch = parsed();
        let first = &patch.hunks[0].lines;

        assert_eq!((first[0].old, first[0].new), (Some(1), None), "removed");
        assert_eq!((first[1].old, first[1].new), (None, Some(1)), "added");
        assert_eq!((first[2].old, first[2].new), (Some(2), Some(2)), "context");
    }

    #[test]
    fn choosing_one_hunk_leaves_the_other_out_of_the_patch() {
        let text = parsed()
            .build(&[Chosen::Whole, Chosen::Nothing], Direction::Forward)
            .expect("a patch");

        assert!(text.contains("+ONE"));
        assert!(!text.contains("NINE"), "{text}");
        assert_eq!(text.matches("@@").count(), 2, "one header has two @@");
    }

    /// Staging one line of a hunk keeps the rest of the file exactly as the
    /// index has it, which means an unchosen removal becomes context.
    #[test]
    fn an_unchosen_removal_becomes_context_when_staging() {
        let one_hunk = "\
--- a/n.txt
+++ b/n.txt
@@ -1,4 +1,4 @@
-one
+ONE
-two
+TWO
";
        // Take only the second change: lines 2 and 3 of the body.
        let text = Patch::parse(one_hunk)
            .build(&[Chosen::Lines(vec![2, 3])], Direction::Forward)
            .expect("a patch");

        assert!(text.contains("\n one\n"), "kept as context: {text}");
        assert!(!text.contains("+ONE"), "not added: {text}");
        assert!(text.contains("-two") && text.contains("+TWO"));
        // Two lines each side: `one` carried through, `two` becoming `TWO`.
        assert!(
            text.contains("@@ -1,2 +1,2 @@"),
            "counts recomputed: {text}"
        );
    }

    /// Unstaging is the mirror image: the index holds the *new* side, so it is
    /// the unchosen addition that has to survive as context.
    #[test]
    fn an_unchosen_addition_becomes_context_when_unstaging() {
        let one_hunk = "\
--- a/n.txt
+++ b/n.txt
@@ -1,4 +1,4 @@
-one
+ONE
-two
+TWO
";
        let text = Patch::parse(one_hunk)
            .build(&[Chosen::Lines(vec![2, 3])], Direction::Reverse)
            .expect("a patch");

        assert!(text.contains("\n ONE\n"), "kept as context: {text}");
        assert!(!text.contains("-one"), "not removed: {text}");
        assert!(text.contains("-two") && text.contains("+TWO"));
    }

    #[test]
    fn choosing_nothing_builds_no_patch() {
        assert!(
            parsed()
                .build(&[Chosen::Nothing, Chosen::Nothing], Direction::Forward)
                .is_none()
        );
        assert!(
            parsed()
                .build(&[Chosen::Lines(vec![])], Direction::Forward)
                .is_none()
        );
    }

    /// A hunk whose only chosen lines are context contributes nothing, and a
    /// patch of preamble alone is not a patch.
    #[test]
    fn a_hunk_with_no_change_left_in_it_is_dropped() {
        assert!(
            parsed()
                .build(
                    &[Chosen::Lines(vec![2]), Chosen::Nothing],
                    Direction::Forward
                )
                .is_none()
        );
    }

    #[test]
    fn a_binary_patch_offers_nothing_to_choose() {
        let patch = Patch::parse(
            "diff --git a/b.bin b/b.bin\nindex 1..2 100644\nBinary files a/b.bin and b/b.bin differ\n",
        );

        assert!(patch.binary);
        assert!(patch.hunks.is_empty());
        assert!(patch.build(&[Chosen::Whole], Direction::Forward).is_none());
    }

    /// The last line of a file with no trailing newline cannot be half-changed:
    /// keeping `two` as context *and* adding `TWO` would need `two` to both end
    /// the file and be followed by a line. So the hunk is taken whole.
    #[test]
    fn a_change_to_a_file_with_no_final_newline_cannot_be_split() {
        let text = "\
--- a/n.txt
+++ b/n.txt
@@ -1,2 +1,2 @@
 one
-two
\\ No newline at end of file
+TWO
\\ No newline at end of file
";
        let patch = Patch::parse(text);
        assert_eq!(patch.hunks[0].lines[2].kind, PatchLineKind::NoNewline);
        assert!(!patch.hunks[0].divisible());

        let built = patch
            .build(&[Chosen::Lines(vec![3])], Direction::Forward)
            .expect("a patch");

        assert!(built.contains("-two"), "the pair came along: {built}");
        assert!(built.contains("+TWO"));
        assert_eq!(built.matches("No newline").count(), 2, "{built}");
    }

    /// A marker against an unchanged last line says nothing about the changes
    /// above it, so those can still be taken one at a time.
    #[test]
    fn a_marker_on_a_context_line_leaves_the_hunk_divisible() {
        let patch = Patch::parse(
            "\
--- a/n.txt
+++ b/n.txt
@@ -1,3 +1,3 @@
-one
+ONE
 two
\\ No newline at end of file
",
        );

        assert!(patch.hunks[0].divisible());
    }

    #[test]
    fn a_hunk_reports_how_many_choices_it_offers() {
        assert_eq!(parsed().hunks[0].changes(), 2);
    }
}

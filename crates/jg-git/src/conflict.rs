//! Conflicts: what a stopped merge or rebase left behind, and undoing it.
//!
//! Resolution works on the markers in the working-tree file rather than on the
//! index stages, because that is the file the user's editor is also looking at:
//! anything done here shows up there and vice versa, and a half-resolved file
//! stays half-resolved in both. It also means "take ours" can be per hunk, which
//! `git checkout --ours` cannot do — that takes the whole file.
//!
//! The parser keeps every marker line it read, so rendering a file with nothing
//! resolved gives back exactly the bytes it started from. That round trip is the
//! property worth having: it is what makes writing the file back safe.

use std::path::PathBuf;

use crate::{Error, ObjectId, Repo};

/// Marker prefixes, as git writes them.
const OURS_MARK: &str = "<<<<<<<";
const BASE_MARK: &str = "|||||||";
const SEP_MARK: &str = "=======";
const THEIRS_MARK: &str = ">>>>>>>";

/// The operation that stopped part-way and left conflicts behind.
///
/// Which one it is decides what the buttons say and what `--abort` and
/// `--continue` have to be run against, so it is worth knowing rather than
/// guessing "merge".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

impl Operation {
    /// The git subcommand that carries this operation's `--abort` and
    /// `--continue`.
    fn command(self) -> &'static str {
        match self {
            Operation::Merge => "merge",
            Operation::Rebase => "rebase",
            Operation::CherryPick => "cherry-pick",
            Operation::Revert => "revert",
        }
    }

    /// How to name it in a sentence.
    pub fn label(self) -> &'static str {
        match self {
            Operation::Merge => "merge",
            Operation::Rebase => "rebase",
            Operation::CherryPick => "cherry-pick",
            Operation::Revert => "revert",
        }
    }
}

/// A repository stopped mid-operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InProgress {
    pub operation: Operation,
    /// What is being applied — the branch being rebased, or the ref merged in.
    pub incoming: Option<String>,
    /// Where a rebase has got to, as `(applied, total)`.
    pub progress: Option<(u32, u32)>,
}

/// A submodule both sides moved: the commits it could point at, read from the
/// index's stages, since a submodule has no file to write markers into.
///
/// `ours` and `theirs` are git's stages 2 and 3. In a rebase that means
/// `ours` is where the branch is being replayed *onto* and `theirs` is the
/// commit being replayed — the screen names them by what they are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmoduleConflict {
    /// What both sides started from. `None` where one side added it.
    pub base: Option<ObjectId>,
    /// `None` where this side deleted it.
    pub ours: Option<ObjectId>,
    pub theirs: Option<ObjectId>,
    /// What the submodule has checked out right now, which may be neither —
    /// someone may have gone in and checked out the commit they want.
    pub checked_out: Option<ObjectId>,
}

/// One `<<<<<<< / ======= / >>>>>>>` block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub ours_label: String,
    pub theirs_label: String,
    /// Present only when the file was written in `diff3` style, which also
    /// records what both sides started from.
    pub base_label: Option<String>,
    pub ours: Vec<String>,
    pub theirs: Vec<String>,
    pub base: Option<Vec<String>>,
    /// The marker lines exactly as they were read, in file order. Kept rather
    /// than rebuilt from the labels so that rendering an unresolved hunk gives
    /// back the bytes it came from, whatever the line endings or spacing.
    markers: Markers,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Markers {
    ours: String,
    base: Option<String>,
    separator: String,
    theirs: String,
}

/// A run of a conflicted file: either untouched text, or a conflict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Region {
    Text(Vec<String>),
    /// Boxed because a hunk carries both sides of a conflict and dwarfs a run
    /// of plain text, and most regions of a file are plain text.
    Conflict(Box<Hunk>),
}

/// One entry of a hunk-by-hunk view of a conflicted file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    /// Untouched lines, kept next to a conflict for context.
    Context(Vec<String>),
    /// How many untouched lines were skipped over.
    Elision(usize),
    /// The nth conflict of the file, indexed as [`ConflictFile::render`] wants
    /// its choices.
    Conflict(usize),
}

/// Where a line of the inline view came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Outside any conflict.
    Context,
    Ours,
    Theirs,
    /// What both sides started from, in a `diff3`-style file.
    Base,
}

/// One line of the whole file, tagged with where it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineLine {
    pub text: String,
    pub origin: Origin,
    /// Which conflict the line belongs to, for highlighting and for stepping
    /// from one to the next.
    pub conflict: Option<usize>,
    /// Whether that conflict has been answered.
    pub resolved: bool,
}

/// The row each conflict starts at, for stepping through them.
pub fn conflict_starts(lines: &[InlineLine]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut seen = None;

    for (row, line) in lines.iter().enumerate() {
        if line.conflict.is_some() && line.conflict != seen {
            out.push(row);
        }
        seen = line.conflict;
    }

    out
}

/// A working-tree file with conflict markers in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictFile {
    pub regions: Vec<Region>,
    /// Whether the file ended with a newline, so writing it back does not add
    /// or drop one.
    trailing_newline: bool,
}

impl ConflictFile {
    /// The hunks, in the order they appear. Their positions are the indices
    /// [`ConflictFile::render`] expects choices at.
    pub fn hunks(&self) -> impl Iterator<Item = &Hunk> {
        self.regions.iter().filter_map(|r| match r {
            Region::Conflict(hunk) => Some(hunk.as_ref()),
            Region::Text(_) => None,
        })
    }

    pub fn hunk_count(&self) -> usize {
        self.hunks().count()
    }

    /// The file arranged for a hunk-by-hunk view: each conflict with up to
    /// `context` untouched lines either side of it, and the stretches in
    /// between elided.
    ///
    /// A run of text shorter than the context wanted on both sides of it is
    /// emitted **once**, as a single block between the two conflicts, rather
    /// than as the tail of one and the head of the next. Repeating those lines
    /// would read as though the code appeared twice.
    pub fn blocks(&self, context: usize) -> Vec<Block> {
        let mut out = Vec::new();
        let mut index = 0;
        let last = self.regions.len().saturating_sub(1);

        for (i, region) in self.regions.iter().enumerate() {
            let lines = match region {
                Region::Conflict(_) => {
                    out.push(Block::Conflict(index));
                    index += 1;
                    continue;
                }
                Region::Text(lines) => lines,
            };

            // Regions alternate, so a run of text has a conflict on any side it
            // is not an end of the file on.
            let head = if i > 0 { context } else { 0 };
            let tail = if i < last { context } else { 0 };

            if head + tail >= lines.len() {
                if !lines.is_empty() {
                    out.push(Block::Context(lines.clone()));
                }
                continue;
            }

            if head > 0 {
                out.push(Block::Context(lines[..head].to_vec()));
            }
            out.push(Block::Elision(lines.len() - head - tail));
            if tail > 0 {
                out.push(Block::Context(lines[lines.len() - tail..].to_vec()));
            }
        }

        out
    }

    /// The whole file as one column, with `takes[i]` applied to hunk `i`.
    ///
    /// An unanswered conflict contributes both sides, marked as such, so it can
    /// be highlighted in place; an answered one contributes only what was
    /// chosen. Reading down this is reading the file as it now stands.
    pub fn inline(&self, takes: &[Option<Take>]) -> Vec<InlineLine> {
        let mut out = Vec::new();
        let mut index = 0;

        for region in &self.regions {
            let hunk = match region {
                Region::Text(lines) => {
                    out.extend(lines.iter().map(|text| InlineLine {
                        text: text.clone(),
                        origin: Origin::Context,
                        conflict: None,
                        resolved: false,
                    }));
                    continue;
                }
                Region::Conflict(hunk) => hunk,
            };

            let take = takes.get(index).copied().flatten();
            let mut push = |origin: Origin, lines: &[String]| {
                out.extend(lines.iter().map(|text| InlineLine {
                    text: text.clone(),
                    origin,
                    conflict: Some(index),
                    resolved: take.is_some(),
                }));
            };

            match take {
                Some(Take::Ours) => push(Origin::Ours, &hunk.ours),
                Some(Take::Theirs) => push(Origin::Theirs, &hunk.theirs),
                Some(Take::Both) => {
                    push(Origin::Ours, &hunk.ours);
                    push(Origin::Theirs, &hunk.theirs);
                }
                None => {
                    push(Origin::Ours, &hunk.ours);
                    if let Some(base) = &hunk.base {
                        push(Origin::Base, base);
                    }
                    push(Origin::Theirs, &hunk.theirs);
                }
            }

            index += 1;
        }

        out
    }

    /// Write the file out with `takes[i]` applied to hunk `i`.
    ///
    /// A hunk with no choice keeps its markers, so a partly-resolved file is
    /// still a conflicted file — which is what stops it being committed by
    /// accident. Missing entries count as no choice.
    pub fn render(&self, takes: &[Option<Take>]) -> String {
        let mut out: Vec<String> = Vec::new();
        let mut nth = 0;

        for region in &self.regions {
            match region {
                Region::Text(lines) => out.extend(lines.iter().cloned()),
                Region::Conflict(hunk) => {
                    let take = takes.get(nth).copied().flatten();
                    nth += 1;

                    match take {
                        Some(Take::Ours) => out.extend(hunk.ours.iter().cloned()),
                        Some(Take::Theirs) => out.extend(hunk.theirs.iter().cloned()),
                        Some(Take::Both) => {
                            out.extend(hunk.ours.iter().cloned());
                            out.extend(hunk.theirs.iter().cloned());
                        }
                        None => {
                            out.push(hunk.markers.ours.clone());
                            out.extend(hunk.ours.iter().cloned());

                            if let (Some(marker), Some(base)) = (&hunk.markers.base, &hunk.base) {
                                out.push(marker.clone());
                                out.extend(base.iter().cloned());
                            }

                            out.push(hunk.markers.separator.clone());
                            out.extend(hunk.theirs.iter().cloned());
                            out.push(hunk.markers.theirs.clone());
                        }
                    }
                }
            }
        }

        let mut text = out.join("\n");
        if self.trailing_newline && !text.is_empty() {
            text.push('\n');
        }
        text
    }
}

/// Which side of a conflict to keep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Take {
    Ours,
    Theirs,
    /// Both, ours first — the usual answer when the two sides added different
    /// things rather than changed the same thing.
    Both,
}

/// Read the conflict markers out of a file, or `None` if there are none.
///
/// A malformed conflict — one that runs off the end of the file — is handed
/// back as plain text rather than guessed at. Rewriting a file on a guess is
/// how an editor eats someone's work.
pub fn parse(text: &str) -> Option<ConflictFile> {
    let trailing_newline = text.ends_with('\n');
    let body = text.strip_suffix('\n').unwrap_or(text);
    // An empty file has no lines, but `"".split` yields one empty string.
    let lines: Vec<&str> = if text.is_empty() {
        Vec::new()
    } else {
        body.split('\n').collect()
    };

    let mut regions: Vec<Region> = Vec::new();
    let mut text_run: Vec<String> = Vec::new();
    let mut found = false;
    let mut i = 0;

    while i < lines.len() {
        let Some(ours_label) = label_of(lines[i], OURS_MARK) else {
            text_run.push(lines[i].to_owned());
            i += 1;
            continue;
        };

        match take_hunk(&lines, i, ours_label) {
            Some((hunk, next)) => {
                if !text_run.is_empty() {
                    regions.push(Region::Text(std::mem::take(&mut text_run)));
                }
                regions.push(Region::Conflict(Box::new(hunk)));
                found = true;
                i = next;
            }
            // Unterminated: the marker is just a line in a file.
            None => {
                text_run.push(lines[i].to_owned());
                i += 1;
            }
        }
    }

    if !found {
        return None;
    }
    if !text_run.is_empty() {
        regions.push(Region::Text(text_run));
    }

    Some(ConflictFile {
        regions,
        trailing_newline,
    })
}

/// Read one complete conflict starting at `start`, and where it ended.
fn take_hunk(lines: &[&str], start: usize, ours_label: String) -> Option<(Hunk, usize)> {
    let mut ours = Vec::new();
    let mut base: Option<Vec<String>> = None;
    let mut base_label = None;
    let mut theirs = Vec::new();

    let mut markers = Markers {
        ours: lines[start].to_owned(),
        base: None,
        separator: SEP_MARK.to_owned(),
        theirs: String::new(),
    };

    // Which section the lines being read belong to.
    enum Side {
        Ours,
        Base,
        Theirs,
    }
    let mut side = Side::Ours;

    let mut i = start + 1;
    while i < lines.len() {
        let line = lines[i];
        let bare = line.trim_end_matches('\r');

        if let Some(label) = label_of(line, BASE_MARK)
            && matches!(side, Side::Ours)
        {
            base_label = Some(label);
            base = Some(Vec::new());
            markers.base = Some(line.to_owned());
            side = Side::Base;
            i += 1;
            continue;
        }
        if bare == SEP_MARK && !matches!(side, Side::Theirs) {
            markers.separator = line.to_owned();
            side = Side::Theirs;
            i += 1;
            continue;
        }
        if let Some(theirs_label) = label_of(line, THEIRS_MARK)
            && matches!(side, Side::Theirs)
        {
            markers.theirs = line.to_owned();
            return Some((
                Hunk {
                    ours_label,
                    theirs_label,
                    base_label,
                    ours,
                    theirs,
                    base,
                    markers,
                },
                i + 1,
            ));
        }
        // A nested `<<<<<<<` means the file is not something to rewrite.
        if label_of(line, OURS_MARK).is_some() {
            return None;
        }

        match side {
            Side::Ours => ours.push(line.to_owned()),
            Side::Base => base.as_mut().expect("base started").push(line.to_owned()),
            Side::Theirs => theirs.push(line.to_owned()),
        }
        i += 1;
    }

    None
}

/// The label after a marker, if `line` is that marker.
fn label_of(line: &str, mark: &str) -> Option<String> {
    let bare = line.trim_end_matches('\r');
    let rest = bare.strip_prefix(mark)?;
    // `<<<<<<<<` is content, not a marker with a label of `<`.
    if rest.starts_with(mark.chars().next().expect("non-empty marker")) {
        return None;
    }
    Some(rest.trim_start().to_owned())
}

impl Repo {
    /// The operation that stopped, if one has.
    ///
    /// Read from the state files in the git directory, the same ones git's own
    /// prompt reads, because there is no other record of it.
    pub fn in_progress(&self) -> Result<Option<InProgress>, Error> {
        let git_dir = self.inner.git_dir();
        let read = |name: &str| -> Option<String> {
            std::fs::read_to_string(git_dir.join(name))
                .ok()
                .map(|s| s.trim().to_owned())
        };

        for dir in ["rebase-merge", "rebase-apply"] {
            if !git_dir.join(dir).is_dir() {
                continue;
            }
            let applied = read(&format!("{dir}/msgnum")).and_then(|s| s.parse().ok());
            let total = read(&format!("{dir}/end")).and_then(|s| s.parse().ok());
            return Ok(Some(InProgress {
                operation: Operation::Rebase,
                incoming: read(&format!("{dir}/head-name"))
                    .map(|name| name.trim_start_matches("refs/heads/").to_owned()),
                progress: applied.zip(total),
            }));
        }

        for (file, operation) in [
            ("MERGE_HEAD", Operation::Merge),
            ("CHERRY_PICK_HEAD", Operation::CherryPick),
            ("REVERT_HEAD", Operation::Revert),
        ] {
            if !git_dir.join(file).exists() {
                continue;
            }
            return Ok(Some(InProgress {
                operation,
                // MERGE_MSG's first line is `Merge branch 'x'`, which names the
                // other side better than a bare object id would.
                incoming: read("MERGE_MSG")
                    .and_then(|msg| msg.lines().next().map(str::to_owned))
                    .or_else(|| read(file).map(|id| id[..7.min(id.len())].to_owned())),
                progress: None,
            }));
        }

        Ok(None)
    }

    /// Undo the operation in progress, putting the repository back.
    pub fn abort(&self) -> Result<(), Error> {
        let Some(state) = self.in_progress()? else {
            return Err(Error::NothingInProgress);
        };
        self.git(&[state.operation.command(), "--abort"])?;
        Ok(())
    }

    /// Carry on now the conflicts are resolved.
    pub fn resume(&self) -> Result<(), Error> {
        let Some(state) = self.in_progress()? else {
            return Err(Error::NothingInProgress);
        };
        // Every `--continue` wants to open an editor on the message git already
        // prepared, and a GUI has no way to show one. `core.editor=true` exits
        // successfully without touching the message, which is the intent.
        self.git(&[
            "-c",
            "core.editor=true",
            state.operation.command(),
            "--continue",
        ])?;
        Ok(())
    }

    /// The commits a conflicted submodule at `path` could point at, or `None`
    /// where `path` is not a conflicted submodule.
    pub fn submodule_conflict(&self, path: &str) -> Result<Option<SubmoduleConflict>, Error> {
        let out = self.git(&["ls-files", "-u", "-z", "--", &crate::work::pathspec(path)])?;
        let mut conflict = SubmoduleConflict {
            base: None,
            ours: None,
            theirs: None,
            checked_out: None,
        };
        let mut gitlink = false;
        // `<mode> <id> <stage>\t<path>`, one record per stage present.
        for record in out.split('\0').filter(|r| !r.is_empty()) {
            let Some((head, _path)) = record.split_once('\t') else {
                continue;
            };
            let mut fields = head.split(' ');
            let (Some(mode), Some(id), Some(stage)) = (fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            gitlink |= mode == "160000";
            let id = ObjectId::from_hex(id.as_bytes()).ok();
            match stage {
                "1" => conflict.base = id,
                "2" => conflict.ours = id,
                "3" => conflict.theirs = id,
                _ => {}
            }
        }
        if !gitlink {
            return Ok(None);
        }

        // Not there at all, or not cloned, is simply nothing checked out.
        conflict.checked_out = self
            .git(&["-C", path, "rev-parse", "--verify", "--quiet", "HEAD"])
            .ok()
            .and_then(|out| ObjectId::from_hex(out.trim().as_bytes()).ok());
        Ok(Some(conflict))
    }

    /// Resolve the submodule at `path` by pointing it at `commit`, and check
    /// that commit out inside it so the working tree agrees.
    ///
    /// The pointer is what the conflict is about, so it is written straight
    /// into the index — a stage-0 entry replaces the conflicted stages, which
    /// is what marks it resolved. The checkout is a courtesy: the commit may
    /// not have been fetched into the submodule, or it may have work in
    /// progress in the way. `false` says it did not happen; the resolution
    /// stands either way.
    pub fn take_submodule(&self, path: &str, commit: ObjectId) -> Result<bool, Error> {
        self.git(&[
            "update-index",
            "--cacheinfo",
            &format!("160000,{commit},{path}"),
        ])?;
        let checked_out = self
            .git(&[
                "-C",
                path,
                "checkout",
                "--quiet",
                "--detach",
                &commit.to_string(),
            ])
            .is_ok();
        Ok(checked_out)
    }

    /// Read a conflicted file and its markers.
    pub fn conflict(&self, path: &str) -> Result<Option<ConflictFile>, Error> {
        let at = self.workdir().ok_or(Error::Bare)?.join(path);
        let text = match std::fs::read(&at) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        // A conflict in a binary file has no markers to show; the caller has to
        // pick a whole side.
        let Ok(text) = String::from_utf8(text) else {
            return Ok(None);
        };

        Ok(parse(&text))
    }

    /// Apply `takes` to the conflicted file at `path` and write it back.
    ///
    /// Staged only once every hunk has an answer: a file with markers still in
    /// it is not resolved, whatever the user clicked.
    pub fn resolve(&self, path: &str, takes: &[Option<Take>]) -> Result<bool, Error> {
        let Some(file) = self.conflict(path)? else {
            return Err(Error::NotConflicted(PathBuf::from(path)));
        };

        self.write_resolution(path, &file, takes)
    }

    /// Apply `takes` to a file already parsed, and write it back.
    ///
    /// Taken rather than re-read so that a caller holding the parse can let the
    /// user change their mind: once a resolution is written the markers are
    /// gone from disk, and re-reading would give nothing left to choose
    /// between.
    pub fn write_resolution(
        &self,
        path: &str,
        file: &ConflictFile,
        takes: &[Option<Take>],
    ) -> Result<bool, Error> {
        let at = self.workdir().ok_or(Error::Bare)?.join(path);
        std::fs::write(&at, file.render(takes))?;

        let hunks = file.hunk_count();
        let done = takes.len() >= hunks && takes.iter().take(hunks).all(Option::is_some);
        if done {
            self.stage(&[path])?;
        }

        Ok(done)
    }

    /// Take one whole side of a conflicted file, for the ones with no markers
    /// to choose between — a binary file, or a path one side deleted.
    pub fn take_file(&self, path: &str, take: Take) -> Result<(), Error> {
        let side = match take {
            Take::Ours => "--ours",
            Take::Theirs => "--theirs",
            Take::Both => return Err(Error::NotConflicted(PathBuf::from(path))),
        };
        self.git(&["checkout", side, "--", path])?;
        self.stage(&[path])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIMPLE: &str = "\
before
<<<<<<< HEAD
ours line
=======
theirs line
>>>>>>> origin/main
after
";

    fn hunks(text: &str) -> Vec<Hunk> {
        parse(text)
            .expect("markers")
            .hunks()
            .cloned()
            .collect::<Vec<_>>()
    }

    #[test]
    fn a_file_without_markers_is_not_a_conflict() {
        assert_eq!(parse("just\nsome\nlines\n"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn both_sides_and_their_labels_are_read() {
        let hunks = hunks(SIMPLE);

        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].ours, ["ours line"]);
        assert_eq!(hunks[0].theirs, ["theirs line"]);
        assert_eq!(hunks[0].ours_label, "HEAD");
        assert_eq!(hunks[0].theirs_label, "origin/main");
        assert_eq!(hunks[0].base, None);
    }

    #[test]
    fn the_text_around_a_conflict_is_kept() {
        let file = parse(SIMPLE).expect("markers");

        assert_eq!(
            file.regions.first(),
            Some(&Region::Text(vec!["before".to_owned()]))
        );
        assert_eq!(
            file.regions.last(),
            Some(&Region::Text(vec!["after".to_owned()]))
        );
    }

    #[test]
    fn diff3_style_also_yields_what_both_sides_started_from() {
        let text = "\
<<<<<<< HEAD
ours
||||||| merged common ancestors
base
=======
theirs
>>>>>>> other
";
        let hunks = hunks(text);

        assert_eq!(
            hunks[0].base.as_deref(),
            Some(["base".to_owned()].as_slice())
        );
        assert_eq!(
            hunks[0].base_label.as_deref(),
            Some("merged common ancestors")
        );
    }

    #[test]
    fn several_conflicts_in_one_file_are_all_found() {
        let text = "\
a
<<<<<<< HEAD
one
=======
two
>>>>>>> other
b
<<<<<<< HEAD
three
=======
four
>>>>>>> other
c
";
        let file = parse(text).expect("markers");

        assert_eq!(file.hunk_count(), 2);
        assert_eq!(file.hunks().nth(1).expect("second").ours, ["three"]);
    }

    #[test]
    fn an_empty_side_is_still_a_side() {
        let text = "<<<<<<< HEAD\n=======\ntheirs\n>>>>>>> other\n";
        let hunks = hunks(text);

        assert!(hunks[0].ours.is_empty());
        assert_eq!(hunks[0].theirs, ["theirs"]);
    }

    /// A file that starts a conflict and never closes it is not something to
    /// rewrite — better to leave it alone than to guess where it ended.
    #[test]
    fn an_unterminated_conflict_is_left_as_text() {
        assert_eq!(parse("<<<<<<< HEAD\nours\nsomething else\n"), None);
    }

    /// A stray marker line is content, not the start of a conflict — a file
    /// documenting how conflicts look is exactly where this happens. The one
    /// below it is still a real conflict and must stay resolvable, and the
    /// stray line must survive being resolved around.
    #[test]
    fn a_marker_that_opens_nothing_is_treated_as_text() {
        let text = "<<<<<<< HEAD\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> other\n";
        let file = parse(text).expect("the well-formed conflict below it");

        assert_eq!(file.hunk_count(), 1);
        assert_eq!(file.render(&[None]), text);
        assert_eq!(file.render(&[Some(Take::Ours)]), "<<<<<<< HEAD\nours\n");
    }

    // --------------------------------------------------------- rendering ----

    /// The property everything else rests on: rewriting a file with nothing
    /// resolved must give back what was read, byte for byte.
    #[test]
    fn rendering_an_unresolved_file_round_trips() {
        let file = parse(SIMPLE).expect("markers");

        assert_eq!(file.render(&[None]), SIMPLE);
    }

    #[test]
    fn a_diff3_file_round_trips_too() {
        let text = "\
<<<<<<< HEAD
ours
||||||| base label
base
=======
theirs
>>>>>>> other
";
        let file = parse(text).expect("markers");

        assert_eq!(file.render(&[None]), text);
    }

    #[test]
    fn a_file_without_a_trailing_newline_does_not_gain_one() {
        let text = "<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> other";
        let file = parse(text).expect("markers");

        assert_eq!(file.render(&[None]), text);
    }

    #[test]
    fn crlf_line_endings_survive_the_round_trip() {
        let text =
            "before\r\n<<<<<<< HEAD\r\nours\r\n=======\r\ntheirs\r\n>>>>>>> other\r\nafter\r\n";
        let file = parse(text).expect("markers");

        assert_eq!(file.render(&[None]), text);
    }

    #[test]
    fn taking_a_side_leaves_only_that_side_and_no_markers() {
        let file = parse(SIMPLE).expect("markers");

        assert_eq!(
            file.render(&[Some(Take::Ours)]),
            "before\nours line\nafter\n"
        );
        assert_eq!(
            file.render(&[Some(Take::Theirs)]),
            "before\ntheirs line\nafter\n"
        );
    }

    #[test]
    fn taking_both_keeps_ours_first() {
        let file = parse(SIMPLE).expect("markers");

        assert_eq!(
            file.render(&[Some(Take::Both)]),
            "before\nours line\ntheirs line\nafter\n"
        );
    }

    /// Resolving one of two conflicts must leave the other conflicted, or a
    /// half-finished file would look finished.
    #[test]
    fn an_unanswered_hunk_keeps_its_markers() {
        let text = "\
<<<<<<< HEAD
one
=======
two
>>>>>>> other
between
<<<<<<< HEAD
three
=======
four
>>>>>>> other
";
        let file = parse(text).expect("markers");
        let out = file.render(&[Some(Take::Ours), None]);

        assert_eq!(
            out,
            "one\nbetween\n<<<<<<< HEAD\nthree\n=======\nfour\n>>>>>>> other\n"
        );
    }

    #[test]
    fn a_missing_choice_counts_as_no_choice() {
        let file = parse(SIMPLE).expect("markers");

        assert_eq!(file.render(&[]), SIMPLE);
    }

    // ------------------------------------------------------------ context ----

    /// `n` lines of filler, distinguishable so a test can say which survived.
    fn filler(tag: &str, n: usize) -> String {
        (1..=n)
            .map(|i| format!("{tag}{i}\n"))
            .collect::<Vec<_>>()
            .join("")
    }

    fn conflict(ours: &str, theirs: &str) -> String {
        format!("<<<<<<< HEAD\n{ours}\n=======\n{theirs}\n>>>>>>> other\n")
    }

    fn context_of(blocks: &[Block]) -> Vec<String> {
        blocks
            .iter()
            .flat_map(|b| match b {
                Block::Context(lines) => lines.clone(),
                _ => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn a_conflict_is_shown_with_the_lines_either_side_of_it() {
        let text = format!(
            "{}{}{}",
            filler("before", 2),
            conflict("ours", "theirs"),
            filler("after", 2)
        );
        let file = parse(&text).expect("markers");

        let blocks = file.blocks(3);

        assert_eq!(
            blocks,
            [
                Block::Context(vec!["before1".into(), "before2".into()]),
                Block::Conflict(0),
                Block::Context(vec!["after1".into(), "after2".into()]),
            ]
        );
    }

    #[test]
    fn far_away_lines_are_elided_rather_than_shown() {
        let text = format!(
            "{}{}{}",
            filler("before", 10),
            conflict("ours", "theirs"),
            filler("after", 10)
        );
        let file = parse(&text).expect("markers");

        let blocks = file.blocks(3);

        assert_eq!(
            blocks,
            [
                Block::Elision(7),
                Block::Context(vec!["before8".into(), "before9".into(), "before10".into()]),
                Block::Conflict(0),
                Block::Context(vec!["after1".into(), "after2".into(), "after3".into()]),
                Block::Elision(7),
            ]
        );
    }

    /// The refinement this exists for: a short run between two conflicts is the
    /// trailing context of one *and* the leading context of the other. Showing
    /// it twice would read as though the code appeared twice.
    #[test]
    fn lines_shared_between_two_conflicts_are_shown_once() {
        let text = format!(
            "{}{}{}",
            conflict("a", "b"),
            filler("between", 4),
            conflict("c", "d")
        );
        let file = parse(&text).expect("markers");

        let blocks = file.blocks(3);

        assert_eq!(
            blocks,
            [
                Block::Conflict(0),
                Block::Context(vec![
                    "between1".into(),
                    "between2".into(),
                    "between3".into(),
                    "between4".into(),
                ]),
                Block::Conflict(1),
            ]
        );
        let shown = context_of(&blocks);
        let mut unique = shown.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(shown.len(), unique.len(), "no line may appear twice");
    }

    #[test]
    fn a_long_run_between_two_conflicts_keeps_both_ends() {
        let text = format!(
            "{}{}{}",
            conflict("a", "b"),
            filler("between", 20),
            conflict("c", "d")
        );
        let file = parse(&text).expect("markers");

        let blocks = file.blocks(3);

        assert_eq!(
            blocks,
            [
                Block::Conflict(0),
                Block::Context(vec![
                    "between1".into(),
                    "between2".into(),
                    "between3".into()
                ]),
                Block::Elision(14),
                Block::Context(vec![
                    "between18".into(),
                    "between19".into(),
                    "between20".into(),
                ]),
                Block::Conflict(1),
            ]
        );
    }

    #[test]
    fn touching_conflicts_have_nothing_between_them() {
        let text = format!("{}{}", conflict("a", "b"), conflict("c", "d"));
        let file = parse(&text).expect("markers");

        assert_eq!(file.blocks(3), [Block::Conflict(0), Block::Conflict(1)]);
    }

    /// Whatever is kept and whatever is elided must together account for every
    /// untouched line: a view that quietly loses code is worse than no view.
    #[test]
    fn every_untouched_line_is_either_shown_or_counted() {
        let text = format!(
            "{}{}{}{}{}",
            filler("a", 9),
            conflict("x", "y"),
            filler("b", 5),
            conflict("p", "q"),
            filler("c", 40)
        );
        let file = parse(&text).expect("markers");

        for context in [0, 1, 3, 8] {
            let blocks = file.blocks(context);
            let accounted: usize = blocks
                .iter()
                .map(|b| match b {
                    Block::Context(lines) => lines.len(),
                    Block::Elision(n) => *n,
                    Block::Conflict(_) => 0,
                })
                .sum();

            assert_eq!(accounted, 9 + 5 + 40, "at context {context}");
        }
    }

    #[test]
    fn asking_for_no_context_leaves_only_the_conflicts() {
        let text = format!("{}{}{}", filler("a", 4), conflict("x", "y"), filler("b", 4));
        let file = parse(&text).expect("markers");

        assert_eq!(
            file.blocks(0),
            [Block::Elision(4), Block::Conflict(0), Block::Elision(4)]
        );
    }

    // ------------------------------------------------------------- inline ----

    #[test]
    fn an_unanswered_conflict_contributes_both_sides() {
        let file = parse(SIMPLE).expect("markers");

        let lines = file.inline(&[None]);

        assert_eq!(
            lines
                .iter()
                .map(|l| (l.text.as_str(), l.origin, l.conflict))
                .collect::<Vec<_>>(),
            [
                ("before", Origin::Context, None),
                ("ours line", Origin::Ours, Some(0)),
                ("theirs line", Origin::Theirs, Some(0)),
                ("after", Origin::Context, None),
            ]
        );
        assert!(lines.iter().all(|l| !l.resolved));
    }

    #[test]
    fn an_answered_conflict_contributes_only_what_was_chosen() {
        let file = parse(SIMPLE).expect("markers");

        let lines = file.inline(&[Some(Take::Theirs)]);

        assert_eq!(
            lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            ["before", "theirs line", "after"]
        );
        assert!(lines[1].resolved);
    }

    #[test]
    fn a_diff3_conflict_shows_what_both_sides_started_from() {
        let text = "<<<<<<< HEAD\nours\n||||||| base\nwas\n=======\ntheirs\n>>>>>>> other\n";
        let file = parse(text).expect("markers");

        let origins: Vec<Origin> = file.inline(&[None]).iter().map(|l| l.origin).collect();

        assert_eq!(origins, [Origin::Ours, Origin::Base, Origin::Theirs]);
    }

    /// The inline view and the file written to disk are two renderings of one
    /// decision. Once every conflict is answered they must agree exactly, or
    /// the user is reading something other than what they will commit.
    #[test]
    fn a_fully_answered_inline_view_matches_what_would_be_written() {
        let text = format!(
            "{}{}{}{}{}",
            filler("a", 3),
            conflict("x", "y"),
            filler("b", 2),
            conflict("p", "q"),
            filler("c", 3)
        );
        let file = parse(&text).expect("markers");

        for takes in [
            [Some(Take::Ours), Some(Take::Theirs)],
            [Some(Take::Both), Some(Take::Ours)],
            [Some(Take::Theirs), Some(Take::Both)],
        ] {
            let inline = file.inline(&takes);
            let text: Vec<&str> = inline.iter().map(|l| l.text.as_str()).collect();
            let written = file.render(&takes);

            assert_eq!(text.join("\n") + "\n", written, "for {takes:?}");
        }
    }

    #[test]
    fn conflicts_are_found_where_they_start() {
        let text = format!(
            "{}{}{}{}",
            filler("a", 2),
            conflict("x", "y"),
            filler("b", 2),
            conflict("p", "q")
        );
        let file = parse(&text).expect("markers");

        let lines = file.inline(&[None, None]);

        // 2 context, then ours+theirs, then 2 context, then the second.
        assert_eq!(conflict_starts(&lines), [2, 6]);
    }

    #[test]
    fn a_file_with_nothing_answered_still_has_one_start_per_conflict() {
        let text = format!("{}{}", conflict("x", "y"), conflict("p", "q"));
        let file = parse(&text).expect("markers");

        let starts = conflict_starts(&file.inline(&[]));

        assert_eq!(starts.len(), file.hunk_count());
        assert_eq!(starts, [0, 2]);
    }
}

//! Cloning a repository, and reading what git says while it happens.
//!
//! This is the one place that parses git's *human* output rather than a
//! porcelain format, because there is no porcelain for progress — `git clone`
//! writes it to stderr for a terminal to overwrite. That output is translated,
//! so the command is run under a fixed locale; see [`clone`].

use std::io::{BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::Error;

/// How far along one phase of a clone is.
///
/// git reports a sequence of these — counting, compressing, receiving,
/// resolving deltas, checking out — each with its own total, rather than one
/// number for the whole clone. Showing the phase is therefore part of showing
/// the progress: 100% of *Counting objects* is not nearly done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    /// What git is doing, as git names it: `Receiving objects`.
    pub phase: String,
    pub done: u64,
    pub total: u64,
    /// The transfer rate git printed, if this phase moves bytes: `62.78 MiB/s`.
    /// Kept as text — it is git's own formatting, and it is only ever shown.
    pub rate: Option<String>,
}

impl Progress {
    /// Read one line of `git clone --progress` output, if it is progress.
    ///
    /// The shape is `[remote: ]<phase>:  <n>% (<done>/<total>)[, …][, done.]`,
    /// padded with spaces so each line covers the longer one before it. Lines
    /// with no `(done/total)` in them — `Enumerating objects: 3034, done.` —
    /// are not progress: there is no fraction to draw from a count on its own.
    pub fn parse(line: &str) -> Option<Self> {
        // `remote:` says where the work happens, not what it is.
        let line = line.trim().strip_prefix("remote:").unwrap_or(line).trim();

        let (phase, rest) = line.split_once(':')?;
        let phase = phase.trim();
        if phase.is_empty() || !rest.contains('%') {
            return None;
        }

        let counts = rest.split_once('(')?.1.split_once(')')?.0;
        let (done, total) = counts.split_once('/')?;
        let done = done.trim().parse().ok()?;
        let total = total.trim().parse().ok()?;

        Some(Self {
            phase: phase.to_owned(),
            done,
            total,
            rate: rate(rest),
        })
    }

    /// How far through this phase, between 0 and 1.
    ///
    /// A phase with nothing in it is complete rather than undefined: git
    /// reports `(0/0)` for deltas in a repository that has none, and a bar
    /// cannot be drawn a NaN wide.
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            return 1.0;
        }
        (self.done as f32 / self.total as f32).clamp(0.0, 1.0)
    }
}

/// The rate between the `|` and the next comma: `, 188.35 KiB | 62.78 MiB/s,`.
fn rate(rest: &str) -> Option<String> {
    let after = rest.split_once('|')?.1;
    let rate = after.split(',').next()?.trim();
    (!rate.is_empty()).then(|| rate.to_owned())
}

/// What to call the directory a clone of `url` would go into.
///
/// The last path segment with any `.git` suffix taken off, which is what git
/// itself would have picked. `None` where the URL names no repository, so that
/// a half-typed one proposes nothing rather than something wrong.
pub fn destination(url: &str) -> Option<String> {
    let url = url.trim();

    // A scheme means everything up to the first `/` is a host, so a URL with
    // no path names no repository however much is left of it.
    let (had_scheme, rest) = match url.split_once("://") {
        Some((_, rest)) => (true, rest),
        None => (false, url),
    };
    let rest = rest.trim_end_matches('/');

    let name = match rest.rsplit_once('/') {
        Some((_, name)) => name,
        // Without a scheme this is the scp-style `git@host:repo.git`, whose
        // colon separates a path just as a slash would.
        None if !had_scheme => rest.rsplit_once(':').map_or(rest, |(_, name)| name),
        None => return None,
    };

    let name = name.strip_suffix(".git").unwrap_or(name).trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Clone `url` into `into`, reporting each step git reports.
///
/// `on` is called on the calling thread for every progress line, which is
/// several a second — it should be cheap. `cancel` is read between lines, so a
/// clone still transferring stops promptly; one stalled with the connection
/// open stops when it next says anything, or when it gives up.
///
/// Run under `LC_ALL=C`: the progress lines are prose, and git translates them
/// — on a machine set to Italian this reads `Ricezione degli oggetti`, which
/// no parser written against the English should be expected to survive.
pub fn clone(
    url: &str,
    into: &Path,
    mut on: impl FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<(), Error> {
    // git clones into an empty directory that is already there, and one the
    // user made for it is theirs: only a directory this clone made is taken
    // away again.
    let made_here = !into.exists();
    let mut command = Command::new("git");
    command.args(["clone", "--progress", "--", url]).arg(into);
    let result = stream(command, &format!("git clone {url}"), &mut on, cancel);
    // A failed or cancelled clone can still have made the directory, and
    // leaving a broken one behind means the next attempt fails for a second
    // reason.
    if result.is_err() && made_here {
        remove(into);
    }
    result
}

/// Clone the submodules of the repository at `dir`, and theirs, at the commits
/// it records: `git submodule update --init --recursive`.
///
/// Its own step after [`clone`] rather than `clone --recurse-submodules`: a
/// submodule that cannot be reached — a private one, a host that is down —
/// fails that whole clone, and [`clone`] would then take away a superproject
/// that came down perfectly well. Here a failure leaves it where it is.
/// Reports and cancels as [`clone`] does, but never removes anything.
pub fn clone_submodules(
    dir: &Path,
    mut on: impl FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<(), Error> {
    let mut command = Command::new("git");
    command
        .current_dir(dir)
        .args(["submodule", "update", "--init", "--recursive", "--progress"]);
    stream(
        command,
        "git submodule update --init --recursive",
        &mut on,
        cancel,
    )
}

/// Run `command`, a git that reports progress on stderr, to the end: each
/// progress line to `on`, the rest kept for the error. `what` names it in one.
///
/// Run under `LC_ALL=C`, and with nothing to read on stdin — a run that stops
/// to ask for a password on a terminal nobody is watching would hang for good.
fn stream(
    mut command: Command,
    what: &str,
    on: &mut impl FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<(), Error> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }

    let mut child = command
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;

    let mut said = String::new();
    if let Some(stderr) = child.stderr.take() {
        let mut reader = BufReader::new(stderr);
        // Progress arrives `\r`-separated within one line, so that a terminal
        // overwrites it in place. Splitting on `\n` alone would hold the whole
        // run back as a single unfinished line.
        let mut chunk = Vec::new();
        loop {
            chunk.clear();
            if read_step(&mut reader, &mut chunk)? == 0 {
                break;
            }
            let step = String::from_utf8_lossy(&chunk);
            match Progress::parse(&step) {
                Some(progress) => on(progress),
                // Kept for the error message: git's complaint is here too.
                None => {
                    let step = step.trim();
                    if !step.is_empty() {
                        said.push_str(step);
                        said.push('\n');
                    }
                }
            }

            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::Cancelled);
            }
        }
    }

    let status = child.wait()?;
    if !status.success() {
        return Err(Error::Command {
            command: what.to_owned(),
            stderr: complaint(&said),
        });
    }
    Ok(())
}

/// What git actually complained about, out of everything it said.
///
/// A failed clone's output opens with `Cloning into 'x'...`, which is narration
/// and reads as part of the problem when it is shown as one. Where git marked
/// any line as an error, those lines are the message; where it marked none,
/// everything is kept rather than showing nothing at all.
fn complaint(said: &str) -> String {
    let marked: Vec<&str> = said
        .lines()
        .filter(|line| {
            let line = line.trim_start();
            ["fatal:", "error:", "warning:"]
                .iter()
                .any(|mark| line.starts_with(mark))
        })
        .collect();

    if marked.is_empty() {
        return said.trim().to_owned();
    }
    marked.join("\n")
}

/// Read up to the next `\r` or `\n`, whichever comes first.
fn read_step(reader: &mut BufReader<impl Read>, out: &mut Vec<u8>) -> Result<usize, Error> {
    let mut read = 0;
    let mut byte = [0u8; 1];
    loop {
        match reader.read(&mut byte)? {
            0 => return Ok(read),
            _ => {
                read += 1;
                if byte[0] == b'\r' || byte[0] == b'\n' {
                    return Ok(read);
                }
                out.push(byte[0]);
            }
        }
    }
}

/// Take away a directory a clone left half-made, and say nothing if it is not
/// there — this only ever runs where the clone has already failed.
fn remove(path: &Path) {
    let _ = std::fs::remove_dir_all(path);
}

/// Make a new repository at `path`, creating the directory if it is not there.
///
/// `branch` names the first branch. **`None` falls back to git's own
/// `init.defaultBranch`**, which is what someone who cleared the setting is
/// asking for — a client that could only ever impose its own answer would be
/// deciding something about the user's repositories that git leaves to them.
///
/// Refuses where a repository already exists, rather than running `git init` in
/// it — which is harmless in git but would read here as "created", and the
/// caller only ever asks because it was told there was nothing.
pub fn init(path: &Path, branch: Option<&str>) -> Result<(), Error> {
    if path.join(".git").exists() {
        return Err(Error::AlreadyARepository(path.to_owned()));
    }
    std::fs::create_dir_all(path)?;

    let mut command = Command::new("git");
    command.arg("init").arg("--quiet");
    // Blank is the same as absent: a name of nothing is not a branch, and git
    // rejects `--initial-branch=` rather than ignoring it.
    if let Some(branch) = branch.map(str::trim).filter(|b| !b.is_empty()) {
        command.arg(format!("--initial-branch={branch}"));
    }

    let out = command.arg(path).stdin(Stdio::null()).output()?;

    if !out.status.success() {
        return Err(Error::Command {
            command: "git init".to_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_narration_around_a_failure_is_not_the_failure() {
        let said = "Cloning into '/tmp/nowhere'...\n\
                    fatal: '/tmp/nope.git' does not appear to be a git repository\n\
                    fatal: Could not read from remote repository.";

        assert_eq!(
            complaint(said),
            "fatal: '/tmp/nope.git' does not appear to be a git repository\n\
             fatal: Could not read from remote repository."
        );
    }

    #[test]
    fn an_unmarked_complaint_is_kept_rather_than_swallowed() {
        // Better a message that reads oddly than an empty box where the reason
        // should be.
        assert_eq!(
            complaint("  something went wrong  "),
            "something went wrong"
        );
    }

    #[test]
    fn a_rate_is_only_read_where_git_printed_one() {
        assert_eq!(rate(" 100% (4/4), done."), None);
        assert_eq!(
            rate(" 100% (3034/3034), 188.35 KiB | 62.78 MiB/s, done.").as_deref(),
            Some("62.78 MiB/s")
        );
    }
}

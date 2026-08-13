//! Builds throwaway repositories with the real `git` binary.
//!
//! Fixtures are made by the same tool the user's repositories were made by, so
//! the read layer is always tested against genuine on-disk git data rather than
//! against something gitoxide wrote itself.

// Each test binary includes this module and uses a different part of it.
#![allow(dead_code)]

use std::cell::Cell;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

/// 2026-01-01T00:00:00Z.
const EPOCH: i64 = 1_767_225_600;

pub struct Fixture {
    dir: TempDir,
    /// Advances on every git invocation so that commits are strictly ordered in
    /// time. Equal timestamps would leave newest-first ordering ambiguous and
    /// make the history tests flaky.
    tick: Cell<i64>,
}

impl Fixture {
    /// A new repository with `main` checked out and nothing committed.
    pub fn empty() -> Self {
        let dir = tempfile::tempdir().expect("create temp dir");
        let f = Fixture {
            dir,
            tick: Cell::new(0),
        };
        f.git(&["init", "-b", "main", "--quiet"]);
        f.git(&["config", "user.name", "Test"]);
        f.git(&["config", "user.email", "test@example.com"]);
        f
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn git(&self, args: &[&str]) -> String {
        let at = format!("@{} +0000", EPOCH + self.tick.get() * 60);
        self.tick.set(self.tick.get() + 1);

        let out = Command::new("git")
            .args(args)
            .current_dir(self.path())
            .env("GIT_AUTHOR_DATE", &at)
            .env("GIT_COMMITTER_DATE", &at)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .expect("run git");

        assert!(
            out.status.success(),
            "git {args:?} failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// Commit `message` with a file whose contents make the commit unique.
    pub fn commit(&self, message: &str) -> String {
        let file = self.path().join(format!("{message}.txt"));
        std::fs::write(&file, message).expect("write file");
        self.git(&["add", "."]);
        self.git(&["commit", "--quiet", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }
}

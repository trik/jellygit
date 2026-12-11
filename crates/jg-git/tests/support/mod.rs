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
    /// Holds the clock still, for the tests that are about equal times.
    frozen: Cell<bool>,
}

impl Fixture {
    /// A new repository with `main` checked out and nothing committed.
    pub fn empty() -> Self {
        let dir = tempfile::tempdir().expect("create temp dir");
        let f = Fixture {
            dir,
            tick: Cell::new(0),
            frozen: Cell::new(false),
        };
        f.git(&["init", "-b", "main", "--quiet"]);
        f.git(&["config", "user.name", "Test"]);
        f.git(&["config", "user.email", "test@example.com"]);
        // The write layer runs git with the developer's own configuration, on
        // purpose — inheriting credential helpers and hooks is why it shells out
        // at all. Signing is the one setting that would make these tests depend
        // on a key being present, so turn it off locally.
        f.git(&["config", "commit.gpgsign", "false"]);
        // And line endings are the one that made them depend on the *platform*.
        // A fixture's own git runs with global and system config nulled, but the
        // layer under test does not — so on Windows, where `core.autocrlf=true`
        // is set system-wide, a file this fixture committed as LF came back from
        // a revert or a hard reset as CRLF, and every assertion about contents
        // failed. Both halves read the repository's *local* config, so pinning
        // it here is what makes them agree.
        f.git(&["config", "core.autocrlf", "false"]);
        f
    }

    /// Stop the clock, or start it again: while stopped, every commit is
    /// made at the same second, as a rebase or a script makes them.
    pub fn freeze(&self, frozen: bool) {
        self.frozen.set(frozen);
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// Open the fixture through the layer under test.
    pub fn repo(&self) -> jg_git::Repo {
        jg_git::Repo::open(self.path()).expect("open fixture")
    }

    pub fn write(&self, path: &str, contents: &str) {
        let at = self.path().join(path);
        if let Some(parent) = at.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        std::fs::write(at, contents).expect("write file");
    }

    pub fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.path().join(path)).expect("read file")
    }

    pub fn exists(&self, path: &str) -> bool {
        self.path().join(path).exists()
    }

    pub fn remove(&self, path: &str) {
        std::fs::remove_file(self.path().join(path)).expect("remove file");
    }

    pub fn git(&self, args: &[&str]) -> String {
        self.try_git(args)
            .unwrap_or_else(|stderr| panic!("git {args:?} failed:\n{stderr}"))
    }

    /// Run git and hand back stderr on failure, for the commands a fixture
    /// *wants* to fail — a conflicting merge, say.
    pub fn try_git(&self, args: &[&str]) -> Result<String, String> {
        let at = format!("@{} +0000", EPOCH + self.tick.get() * 60);
        if !self.frozen.get() {
            self.tick.set(self.tick.get() + 1);
        }

        let out = Command::new("git")
            .args(args)
            .current_dir(self.path())
            .env("GIT_AUTHOR_DATE", &at)
            .env("GIT_COMMITTER_DATE", &at)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .expect("run git");

        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if out.status.success() {
            Ok(stdout)
        } else {
            Err(String::from_utf8_lossy(&out.stderr).into_owned())
        }
    }

    /// Give the fixture a bare repository to push to and fetch from, over the
    /// file transport. The returned directory owns it — drop it and it is gone.
    pub fn add_remote(&self, name: &str) -> TempDir {
        let dir = tempfile::tempdir().expect("create temp dir");
        let out = Command::new("git")
            .args(["init", "--bare", "--quiet", "-b", "main"])
            .arg(dir.path())
            .output()
            .expect("run git");
        assert!(out.status.success(), "git init --bare failed");

        self.git(&[
            "remote",
            "add",
            name,
            dir.path().to_str().expect("utf-8 path"),
        ]);
        dir
    }

    /// Two branches that changed the same lines, ready to collide.
    ///
    /// `main` is checked out with `ours`; `other` holds `theirs`. Both descend
    /// from a common base, so merging or rebasing one onto the other conflicts
    /// in `shared.txt` and nowhere else.
    pub fn diverged(&self) {
        self.write("shared.txt", "top\nbase\nbottom\n");
        self.write("quiet.txt", "untouched\n");
        self.git(&["add", "."]);
        self.git(&["commit", "--quiet", "-m", "base"]);

        self.git(&["checkout", "--quiet", "-b", "other"]);
        self.write("shared.txt", "top\ntheirs\nbottom\n");
        self.git(&["commit", "--quiet", "-am", "theirs"]);

        self.git(&["checkout", "--quiet", "main"]);
        self.write("shared.txt", "top\nours\nbottom\n");
        self.git(&["commit", "--quiet", "-am", "ours"]);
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

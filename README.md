# jellygit

A fast, native git GUI with a branch graph you can actually read.

Cross-platform (Linux, macOS, Windows), written in Rust, rendered on the GPU.
It is a git client and nothing else — no AI, no issue tracker, no account.

## Why

Commercial git GUIs get the branch visualisation right and the performance
wrong. jellygit is an attempt to keep the first and fix the second: the graph
layout is a pure, allocation-light pass over the commit list, history is read
through [gitoxide] rather than libgit2, and the UI never blocks on git.

## Status

Usable for day-to-day work, and every screen its design system specifies is
built.

- **History** — the branch graph, virtualised over a hundred thousand commits,
  with a commit's message, files and diffs beside it. Searchable by summary,
  author or hash.
- **Changes** — staged and unstaged halves of the working tree, staging by file,
  by hunk or by single line, discard, commit and amend.
- **Conflicts** — a stopped merge, rebase, cherry-pick or revert resolved hunk
  by hunk, in a side-by-side view or inline over the whole file, with abort and
  continue.
- **Branches, remotes and stashes** — create, check out and delete; fetch, push,
  and a pull that asks how to reconcile a divergence rather than refusing it;
  stash with pop, apply and drop.
- **Commits** — check out, revert, cherry-pick, reset and tag.
- **Clone** — with live progress and cancel — and **Settings**.

The history can be narrowed to `All`, `Local` or `Remote` — which changes the
refs it is walked from, so what you get is a smaller true graph rather than a
filtered one.

<kbd>Ctrl</kbd><kbd>K</kbd> opens a command palette over everything the app can
do, local branches included, matched by subsequence — `gth` finds *Go to
History*.

Not yet: a self-updater — a build has to be replaced by hand.

### Performance

Cold, on the odoo repository (343,716 commits, 27,206 merges):

| Commits read | History walk | Layout | Total  |
| ------------ | ------------ | ------ | ------ |
| 100,000      | 639 ms       | 42 ms  | 683 ms |
| 343,716      | 1.99 s       | 282 ms | 2.28 s |

Measure it yourself on any repository:

```sh
cargo run --release --example walk -- /path/to/repo
```

Only the rows on screen are laid out and painted, so a frame costs what the
window is tall, not what the repository is big.

## Architecture

| Crate      | Responsibility                                                    |
| ---------- | ----------------------------------------------------------------- |
| `jg-graph` | Assigns commits to lanes and emits the segments to paint. Pure; knows nothing about git. |
| `jg-git`   | Repository access. Reads go through gitoxide; writes shell out to the `git` binary so credential helpers, hooks and config all behave exactly as they do on the command line. |
| `jg-app`   | Everything under the UI that is not git itself: the worker thread the UI hands git work to, settings, the session, recent repositories, hidden refs, the file watcher, history search, the command palette's commands. Knows no UI toolkit. |
| `jellygit` | The [GPUI] application, on [gpui-kit]: repository browsing, the graph, diffs, the Changes and Conflicts screens. Its tests drive the real window headless, with real clicks against real repositories. |

## Installing

Built binaries for Linux, macOS (Apple silicon and Intel) and Windows are
attached to each [release]. Unpack the archive and run `jellygit`.

**They are not notarised**, which needs a paid Apple Developer account. On
macOS this only bites when the archive is downloaded through a *browser*:
that is what attaches the `com.apple.quarantine` attribute Gatekeeper acts on.
Downloading it with `curl` or `gh` does not attach it, and the binary just
runs:

```sh
gh release download --repo trik/jellygit --pattern '*aarch64-apple-darwin*'
```

If you did use a browser, take the attribute off:

```sh
xattr -d com.apple.quarantine jellygit
```

On Windows, SmartScreen will warn about an unrecognised publisher.

Building from source avoids all of it, and takes one command:

## Building

```sh
cargo run --release
```

## Development

The project is written test-first. `jg-graph` in particular is covered by
structural invariants checked over generated histories — that every line drawn
out of one row is received by the next, that no segment is painted twice, that a
complete history leaves no lane open. The `jg-git` suite builds its fixtures
with the real `git` binary, so the read layer is tested against genuine on-disk
data rather than against something written for it. Run them with:

```sh
cargo test
```

The toolchain is pinned in `rust-toolchain.toml`, so `cargo` fetches the right
version on its own. CI runs formatting, clippy and the full suite on Linux,
macOS and Windows:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
```

## Licence

MIT OR Apache-2.0, at your option.

[gitoxide]: https://github.com/GitoxideLabs/gitoxide
[GPUI]: https://www.gpui.rs
[gpui-kit]: https://crates.io/crates/gpui-kit
[release]: https://github.com/trik/jellygit/releases

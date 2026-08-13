# Changelog

All notable changes to this project are documented here.

The format follows [Keep a Changelog], and the project adheres to
[Semantic Versioning].

## [Unreleased]

### Added

- **Commit graph lane layout** (`jg-graph`). Assigns each commit a lane and
  emits the segments to paint around it, in the GitKraken shape: a commit holds
  its lane along its first-parent line, merged-in branches arrive as diagonals,
  everything else runs straight down. Pure and pixel-free, so it can run over a
  whole history and be redrawn at any zoom without recomputing.
- **Repository reads over gitoxide** (`jg-git`). Discovery, HEAD, refs peeled to
  commits, a newest-first history walk from every ref, a commit's changed files
  against its first parent, and per-file diffs with hunk elision and binary
  detection.
- **The application** (`jellygit`). Refs sidebar, virtualised commit list with
  the graph painted alongside, ref badges, author and date columns, and a commit
  detail pane with a changed-file list and diff view. All git work runs on a
  worker thread, so the window keeps redrawing while history loads.
- `cargo run --release --example walk -- <repo>` times the cold read path.

### Performance

Cold, on the odoo repository (343,716 commits, 27,206 merges, 98 refs):

| Commits read | History walk | Layout | Total  |
| ------------ | ------------ | ------ | ------ |
| 100,000      | 639 ms       | 42 ms  | 683 ms |
| 343,716      | 1.99 s       | 282 ms | 2.28 s |

Rendering cost is set by the height of the window rather than the size of the
repository: only the rows on screen are painted.

[Keep a Changelog]: https://keepachangelog.com/en/1.1.0/
[Semantic Versioning]: https://semver.org/spec/v2.0.0.html

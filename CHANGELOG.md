# Changelog

All notable changes to this project are documented here.

The format follows [Keep a Changelog], and the project adheres to
[Semantic Versioning].

## [Unreleased]

### Added

- **The Jellygit design system**, ported to Rust as a token layer: colour ramps
  with semantic aliases resolved per theme, a 4px spacing scale, the type ramp
  and the chrome metrics. **Light and dark are both implemented** and switchable
  from the toolbar.
- Hanken Grotesk and JetBrains Mono are vendored at regular, medium, semibold
  and bold (676 KB total, both OFL). egui cannot load fonts from a CDN and does
  not synthesise weights, so each face is embedded and registered as its own
  family.
- Diff lines carry 1-based line numbers per side, so the diff view can print the
  old and new gutter columns the design system asks for, with a jelly fill and a
  saturated stripe marking each change.
- The commit list gained a short-hash column and relative ages (`2h`, `5mo`),
  laid out in fixed columns so the eye can scan down them. Selection is a jelly
  fill plus a rule inside the left edge rather than a border around the row.
- HEAD is drawn as a haloed node, and hovering a row fades every branch line but
  the one it sits on.

### Changed

- The graph palette is now **8 lanes, not 10**, matching `tokens/graph.css`.
  `jg_graph::PALETTE_LEN` changed accordingly.
- Row height is 28px and lane colours come from the design system's lane ramp,
  per theme. Ref badges take lane colours rather than semantic ones, so a branch
  never reads as an error.

### Known issues

- `tokens/graph.css` states the lane ramp was chosen for distance from the diff
  green and red, but lane 6 *is* the success green exactly (`#34D07E` dark,
  `#17A85F` light), and on dark lane 2 sits 24 units from `--diff-del-fg`. The
  port follows the design system as written; resolving it is a design decision.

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

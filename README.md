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

Early. The current milestone is a read-only vertical slice: open a repository,
render the graph, browse commits and their diffs.

- [x] `jg-graph` — lane layout for the commit graph
- [ ] `jg-git` — history, refs and diffs over gitoxide
- [ ] `jellygit` — the egui application

## Architecture

| Crate      | Responsibility                                                    |
| ---------- | ----------------------------------------------------------------- |
| `jg-graph` | Assigns commits to lanes and emits the segments to paint. Pure; knows nothing about git. |
| `jg-git`   | Repository access. Reads go through gitoxide; writes shell out to the `git` binary so credential helpers, hooks and config all behave exactly as they do on the command line. |
| `jellygit` | The [egui] application: repository browsing, the graph canvas, diffs. |

## Building

```sh
cargo run --release
```

## Development

The project is written test-first. `jg-graph` in particular is covered by
structural invariants checked over generated histories — that every line drawn
out of one row is received by the next, that no segment is painted twice, that a
complete history leaves no lane open. Run them with:

```sh
cargo test
```

## Licence

MIT OR Apache-2.0, at your option.

[gitoxide]: https://github.com/GitoxideLabs/gitoxide
[egui]: https://github.com/emilk/egui

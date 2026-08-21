# Changelog

All notable changes to this project are documented here.

The format follows [Keep a Changelog], and the project adheres to
[Semantic Versioning].

## [Unreleased]

### Added

- **The design system's icons**, all 23 of them, and the beginnings of the
  component layer that has been deferred since the first milestone. The
  interface had drifted into being text and nothing else, which is not what the
  design asks for anywhere.
  - **Rendered from the design system's own path data**, copied out of its `I`
    object into SVG assets and drawn through `resvg`. This is the one place the
    port reaches for a library instead of a `Painter`: a line or a circle would
    be a few lines of code, but the gear, the folder and the tag are bezier
    paths that would be copied wrong sooner or later, and copied wrong is
    invisible until somebody looks.
  - **Stroked white, tinted at the call site.** egui tints by multiplying and
    white is the identity for that, so one asset serves every colour and a
    glyph inherits the palette rather than pinning a colour of its own.
  - **`Button` has its four variants and two of its three sizes**, so a
    destructive action, a primary one and a quiet one no longer look alike.
    Fetch, Pull and Push carry the design's download and upload glyphs, Push is
    the primary one, and Refresh is a bare `IconButton` as it is there.
  - **`RefLabel` as specified**: a branch or tag glyph, a tinted border, and
    `HEAD` after the name where that is what it is — rather than a plain
    rounded rectangle that made a branch and a tag differ only in colour.
  - **`Avatar`**: an author's initials in a lane colour, in front of their name
    in the commit list. The colour comes from the design system's own hash of
    the name, so the same person is the same colour in every list without
    anything being stored.
  - The sidebar's screens carry their glyphs and a count in a `Badge`, as
    `AppShell.jsx` draws them.
- **The commit detail opens at the right**, where the design system puts it and
  at the width it gives it — with **Below** kept as a setting rather than
  dropped. The bottom placement was never a decision, only what the port grew;
  which reads better depends on the window, so it is offered rather than
  imposed. Right is the default.

### Added

  - **`Panel`**, the piece the port was missing more than any single control:
    a bordered, rounded surface with an uppercase title bar and its actions at
    the right, with the 8px gutter the design leaves around one. Drawing these
    regions flat — separated by rules and whitespace alone — was most of why
    the interface read as bare beside its own mockups. A panel says *this
    content is one thing*, which a separator only implies. **Every screen the
    design system frames is framed** — History, the commit detail, the Changes
    screen's three, the Conflicts screen's two and the Settings screen's two —
    and the detail's has the close the design gives it.
  - **Clone stays unframed, because the design system draws it that way**: a
    centred 520px form on the bare background, with no panel anywhere on the
    screen. Its recent rows did lack the folder and chevron glyphs the design
    gives them, and now carry both.
  - **A panel's title says whether it is a name or a path.** The design system
    capitalises its title unconditionally and then hands a file path to it on
    three of its own screens — fine in a mockup of short names, wrong the
    moment a real one arrives, because `SRC/RENDER/LANE.RS` names no file and a
    path is the one label here a reader may need to retype. Paths keep their
    case and are set in the mono face; everything else takes the caps.
  - **The header lays its actions out first and gives the title what is left.**
    The other way round is what it did while every title was short, and it lets
    a long path push the actions past the right edge — where they do not
    disappear, they draw over one another.
  - **A panel is a column whatever the caller's layout was.** Placed in a
    horizontal row it inherited that direction and laid its body out *beside*
    its header rather than under it — off the panel, off the screen, with the
    frame and the title still drawing normally. It is now explicit.
  - **A panel takes the room it was given, not the room its content wanted**,
    which is `flex:1, minHeight:0` on every one of the design's own screens. An
    empty one was a stub of a box adrift in the middle of the pane.
  - **Every screen swept.** Commit, Discard, Stash, Abort, Continue, Clone,
    Browse, and every dialog's confirm-and-cancel pair are the design system's
    buttons now rather than egui's default — so the destructive ones are red,
    the primary one on each screen is filled, and the quiet ones stopped
    shouting. The search box has its magnifier and the sidebar's new-branch
    control is a `+` glyph rather than a plus typed as text.

- **CI on Linux, macOS and Windows**, running formatting, clippy and the whole
  suite. Cross-platform had been a claim since the first commit — the reason
  this exists is that GitKraken ran on all three, and jellygit had only ever
  been built on one. It now builds and passes on all three.
  - The toolchain is not chosen in the workflow: `rust-toolchain.toml` pins it
    and rustup honours that file, so CI builds with what a contributor builds
    with and bumping it stays one edit in one place.
  - Three things the first Windows runs found were assumptions in the *tests*,
    not in the client: a fixture that pinned git's configuration for its own
    calls but not for the layer under test, so `core.autocrlf` reached one and
    not the other; and two files named with characters Windows reserves. The
    cases they covered are kept, expressed in a way that can run everywhere.

- **What can be done to a commit**, in the row of buttons the design system's
  `HistoryScreen` draws at the foot of the detail pane — **Check out**,
  **Revert**, **Cherry-pick**, **Tag…**, **Reset…** and **Copy hash**. Until now
  the only thing a commit in the history could be was branched from.
  - **Revert and cherry-pick are not asked about; reset and tag are.** Both of
    the first two only ever *add* a commit, so the way out of a mistaken one is
    another click. Reset moves a branch off work, and a tag is a name other
    people may fetch — those two get a dialog.
  - **A collision is not a failure**, as with a pull: git stops with the working
    tree half-applied and the Conflicts screen opens on it, banner and all,
    since it already knew what a stopped revert and cherry-pick were.
  - **A merge is reverted against its first parent.** git refuses one without
    being told which side to keep, because in general there is no answer; in a
    history view there is only one, and it is the line the commit already sat
    on.
  - **Reset asks in sentences, not in modes.** Three buttons — keep staged,
    keep unstaged, discard — each saying what happens to the work, rather than
    a mode picker beside one "Reset". Only the third loses anything, and only
    the third is drawn as destructive.
  - **A tag's message decides its kind**, so there is no switch for it: given
    one, git writes a tag object carrying an author and a date; without one the
    name is a bare pointer. The dialog says which is about to happen.
  - Never `--force` on a tag. A name already taken comes back as git's own
    refusal rather than quietly moving a ref somebody may have already fetched.
  - **Delete tag** on the sidebar's tag rows, which notes that a tag already
    pushed stays on the remote until it is deleted there too. Tags can be
    checked out from there as well now, as branches could.

- **Searching the history.** A box in the toolbar finds a commit by summary, by
  author, or by the start of its hash, with <kbd>Ctrl</kbd><kbd>F</kbd> to reach
  it, <kbd>↵</kbd> and <kbd>⇧</kbd><kbd>↵</kbd> to walk the matches in either
  direction, and <kbd>Esc</kbd> to stop.
  - **It marks rows rather than removing them.** The design system's
    `HistoryScreen` filters its list, which works on mock commits because they
    carry their lane as a property; real lanes come from parent links, so a
    filtered list would have to be laid out again over the subset and a commit
    whose parent had been filtered out would come back a *root*. The graph would
    draw a history that never happened. Non-matching rows fade instead, far
    enough to pick the matches out at a glance and not so far that the history
    around them stops being readable — which is the reason for leaving them
    there.
  - **A match is a selection.** Stepping to one opens the commit as clicking it
    would, and brings it to the middle of the window rather than an edge, so
    there is no second kind of "current row" to tell apart from the selection.
  - A hash matches only from its **start**. Anywhere-inside would have `abc`
    hitting a thousand commits in a large repository and burying the two rows
    that were meant.
  - **The window that is loaded is the window that is searched**, and the box
    says how many commits that is — `Search 184,203 commits` — rather than
    implying the whole repository. What is loaded is set by the history limit
    in the settings.

### Fixed

- **Checking out a commit reported all forty characters of its hash.** The same
  request carries a branch name and a raw id, and only one of the two is worth
  printing whole.

- **<kbd>Ctrl</kbd><kbd>O</kbd> could miss.** It tested the modifier state left
  at the end of the frame rather than the modifiers on the key event, and a
  frame carries every event since the last one — so a briefly-held Ctrl was
  already back up by the time the shortcut was looked at, and opening a
  repository silently did nothing. Found by driving the new search box, where
  the same mistake sent <kbd>⇧</kbd><kbd>↵</kbd> forwards instead of back.

### Added

- **The Settings screen**, the last one the design system specifies, and the
  end of the hardcoded-choices inventory that has been accumulating since the
  conflict view.
  - **Only settings that do something.** The design system's own rows are
    largely for things this port does not have — a GPU toggle chosen at
    startup, fonts that are vendored, an external editor, a `git` binary path
    — and a control wired to a preference nothing reads is a lie told in the
    interface. What is there instead: how a pull reconciles a divergence,
    whether a fetch prunes, context lines in a diff and around a conflict,
    which conflict view opens first, theme, graph row height, the history
    window, how untracked directories are listed, and the two thresholds that
    decide when a `+/−` count is not worth reading a file for.
  - **Stored as `key = value` lines** at `<config>/jellygit/settings`, which is
    the shape git's own config has: readable, diffable, and editable by hand.
    Unknown keys are ignored and missing ones take their default, so a file
    written by any build loads — that is the whole compatibility story, and why
    there is no version field.
  - Changing the diff context clears the cached diffs and re-reads, so the
    setting applies to what is already on screen rather than only to the next
    file opened.

### Changed

- **The repository layer takes an `Options`** — diff context, untracked-file
  listing, the counting thresholds, whether a fetch prunes — held on the `Repo`
  rather than passed to each call. A diff taken with three lines of context
  beside a status taken with a different idea of what counts as untracked would
  be two answers about the same repository, and keeping which call got which
  straight would be the caller's problem.

- **The Clone screen**, built from the design system's `CloneScreen`: a remote
  URL, where it should land, and the clone itself with progress as git reports
  it.
  - **The count, not just the bar**, as the design system asks — and the *phase*
    with it, because git's phases each have their own total and 100% of
    *Counting objects* is not nearly done. The transfer rate is shown where git
    prints one.
  - **Cancel** stops the clone and takes the half-made directory away with it,
    so the next attempt does not fail for a second reason. Stopping on request
    is reported as an outcome and not as an error.
  - **The destination is proposed from the URL** — `…/owner/repo.git` offers
    `repo` — under the directory the repositories already opened live in.
    Never a bare relative name: `git clone` resolves one against the directory
    it was run from, and a window has no such directory to speak of.
  - **A failure shows what git said**, minus the narration around it: where git
    marked lines as `fatal:` those are the message, rather than *Cloning
    into '…'* reading as part of the problem.
  - **Recent repositories**, the one thing jellygit now keeps between runs — a
    list of paths at `<config>/jellygit/recent` and nothing else. Everything
    opened goes in it, whether cloned, browsed to, or named on the command line.
  - **Browse** reads what it is given: a folder that is already a repository is
    opened, any other becomes the place to clone into.

- **A remote picker.** Fetch, pull and push act on the remote named beside them,
  and with more than one configured a picker says which — and lets it be
  changed.
  - **The default is git's own**: the checked-out branch's upstream first, so a
    branch tracking a fork is worked against the fork; then the only remote
    there is; then `origin`. This replaces acting on whichever remote sorted
    first, which in a repository with a fork was usually the wrong one.
  - **With a single remote there is no picker**, since there would be nothing to
    pick. The name goes on the buttons' tooltips instead — *Push main — origin*
    — so where a click is about to send work is always readable.
  - **A choice lasts as long as the window and no longer.** Recording it in the
    repository's config would be jellygit quietly changing what a plain
    `git push` in a terminal does, which is not a client's decision to make.
  - A choice that stops matching anything configured falls back to the default
    rather than acting on a name that is not there.

### Fixed

- **Refresh now re-reads the repository's configuration, not just its refs and
  objects.** gitoxide snapshots config when a repository is opened, and
  jellygit holds one handle for as long as the window is open — so a remote
  added or dropped in a terminal was invisible however many times Refresh was
  pressed, while the refs beside it updated. Found by driving the new picker:
  it went on offering a remote that `git remote -v` no longer listed.

- **Per-file line counts**, `+42 −8` at the end of every file row, as the
  design system's `FileRow` asks for. In the working tree they come from
  `--numstat`, for the same reason the status does — they have to agree exactly
  with what the diff pane shows and the commit will record. In a commit's file
  list they are counted on gitoxide from the same `diff_blobs` the diff pane
  draws from, so the number beside a file and the picture behind it cannot
  disagree.
  - Staged and unstaged counts are kept apart, because a file staged one way
    and edited again since has a different count on each side.
  - **An untracked file counts as entirely added.** `git diff` says nothing
    about a file it does not know, and a row with no count beside rows that
    have one reads as broken rather than as new. Counting it means reading it,
    so files over 1 MB are left uncounted, and so are all of them once there
    are more than 200 — a list that long is not being read row by row.
  - A binary file has no count, on either side.

### Changed

- **The commit's file list is painted rather than laid out**, so its paths
  truncate from the *left* like the Changes screen's — the design system asks
  for that so the file name never disappears, and `commit.r…` is not a name.
  Adding the counts made the old right-truncation worse, which is how it was
  noticed.

### Added

- **Stash.** A **Stash** control on the Changes screen puts the working tree
  aside, with a name and a choice about untracked files; the design system's
  pinned card at the foot of the sidebar says how much is put away and opens
  the list, on <kbd>⌘</kbd><kbd>S</kbd>.
  - **Pop**, **Apply** and **Drop** per entry. Apply is the one that keeps the
    stash; the buttons say which is which on hover rather than leaving it to be
    learned.
  - Stashing a clean tree reports "nothing to stash". git exits successfully
    having done nothing, which would otherwise read as "your work is safely put
    away" when there was no work.
  - Untracked files are left where they are unless asked for.
  - **A stash that collides is not a failure**: the work lands in the tree with
    markers around it and the Conflicts screen opens on it, as a stopped merge
    does. git keeps an entry it could not apply, and so does jellygit — dropping
    it would destroy the only copy of that work. Nothing is there to abort or
    continue, so the screen shows no operation banner; resolving the file is all
    there is to do, and the entry is left to drop by hand.
- **Amend.** A checkbox by the commit button replaces the last commit instead of
  adding one, filling the message in from `HEAD` so a typo can be corrected
  where it is read.
  - Amending needs nothing staged: rewording on its own is a normal thing to
    want, and refusing it would mean reaching for the terminal.
  - The message is only filled in when the box is empty, so ticking it never
    overwrites something already typed.
  - The original author is kept — git's default, and the right one, since
    rewording somebody else's commit must not quietly claim it.
  - The button warns that this rewrites history, so a commit already pushed
    will need a forced push.

### Changed

- The reason the commit button is unavailable moved to its own line. At the
  panel width the design system asks for there is no room for a sentence beside
  a checkbox and a button, and the three of them overlapped.

### Added

- **Staging a hunk at a time.** Each hunk in the Changes screen carries its own
  **Stage** — or **Unstage**, on the staged side — so an unrelated fix caught in
  the same file no longer has to be committed along with everything else.
  - The patch is git's own. `git diff` prints it, jellygit splits it into hunks,
    and the chosen parts are reassembled and fed back to `git apply --cached`.
    Building it out of the app's own diff type would mean inventing the parts
    that type discards — the `index` line, `\ No newline at end of file`,
    rename headers — and a patch git printed is a patch git will accept.
  - **The pane now draws the patch it stages from.** It used to draw a diff
    computed separately, which chunks hunks its own way: the hunks on screen
    and the hunks being staged could have disagreed.
  - Only the index moves. The file on disk is what the user is looking at, and
    staging has never been a reason to rewrite it.
  - The patch travels with the choice, as a conflict's parse does, so a hunk is
    staged as it was on screen rather than as it is by the time the click is
    served. A patch that no longer applies is refused by git.
  - An untracked file has nothing in the index to diff against, so it has no
    hunks and falls back to the whole-file view. It is staged whole.
- **Staging single lines.** Clicking a changed line picks it out; the hunk's
  button then reads **Stage 2** and acts on the selection instead of the hunk.
  This is the case whole-hunk staging cannot express: two unrelated edits close
  enough together that git puts them in one hunk.
  - Unstaging is the mirror image, and the difference is not cosmetic. Staging
    leaves an unchosen *removal* as context and drops an unchosen addition;
    unstaging leaves an unchosen *addition* as context and drops the removal.
    Whichever side the index is on has to be left intact.
  - A hunk carrying `\ No newline at end of file` against a changed line is
    offered whole only. Taking half of that change would need the file's last
    line both to end the file and to be followed by another.
  - The selection is dropped whenever the patch is re-read: line 4 of hunk 2
    means nothing once the hunks have been recut.

### Fixed

- The diff pane went on showing a hunk after it had been staged. Nothing
  re-read the patch once the write landed, so the screen offered a hunk that
  had already moved.

### Added

- **Pull asks instead of refusing.** A branch that has moved on both sides is
  the common case, and until now it was met with an error and no way past it.
  The fetch still happens, and then the two histories are put to the user:
  **rebase and fast-forward**, **merge**, or **cancel**.
  - Nothing is written before the answer — not even the fetch's effect on the
    branch — so cancelling is a complete answer and leaves the repository
    exactly as it was.
  - The question says how far apart the two are, in commits.
  - What gets integrated is the commit the dialog described, by id. A fetch in
    between moves `FETCH_HEAD`; it must not quietly change what was agreed to.
  - Either way can collide, and a collision is not an error: git has stopped
    with the working tree half-applied, so the Conflicts screen opens on it
    rather than a red banner appearing.
  - A merge records `Merge origin/main into main` rather than git's
    `Merge commit 'b06ac7f'`, which is what merging by id would otherwise leave
    in the history.
  - A pull with nothing to bring down now says so instead of reporting a pull.

### Changed

- The Conflicts screen opens when conflicts **appear** rather than for as long
  as they are there. It used to be reachable only from the Changes screen, so a
  rebase started from the history left the user where they were; now it opens
  from wherever they are. Clicking back to the history mid-conflict sticks,
  which it would not have under a rule that kept re-asserting itself.

### Fixed

- **"Take theirs" answered the wrong hunk.** The loop over the two sides
  shadowed the hunk index with its own column index, so every "take theirs"
  went to hunk 1 and every "take ours" to hunk 0, whichever hunk was clicked.
  The screen counted the answer and showed the file as resolved; the file on
  disk kept its markers and stayed conflicted, with nothing on screen admitting
  it. Answers are now refused outright if they name a hunk the file does not
  have, so the same mistake cannot corrupt the set silently again.

### Added

- **Conflicts.** A stopped merge, rebase, cherry-pick or revert is now
  recognised for what it is, shown with what it was applying and how far it got,
  and resolvable without leaving the app.
  - Each conflict is shown **hunk by hunk, both sides together**, with take
    ours, take theirs and take both per hunk, and take-all for a whole file.
    Clicking the side already taken puts the hunk back — the only way to change
    your mind once a resolution has reached disk.
  - Resolution works on the **markers in the working-tree file**, not the index
    stages, so it is the same file the user's editor sees and a half-resolved
    file stays half-resolved in both. It also allows per-hunk choices, which
    `git checkout --ours` cannot express: that takes the whole file.
  - A file is staged only once **every** hunk has an answer, so a partly
    resolved file cannot be committed by accident.
  - A conflict with no markers to choose between — a binary file, or one side
    deleting it — offers the whole side instead.
  - **Abort** and **Continue** for whichever operation stopped, with continue
    held back until nothing is conflicted. `--continue` runs with a no-op
    editor: a GUI has no terminal to open one on.
  - The screen appears when conflicts do and goes away when they are over,
    rather than sitting empty.
  - **Each conflict is shown with the code around it**, three untouched lines
    either side as a diff would, with the stretches between elided. A run of
    code short enough to be the trailing context of one conflict *and* the
    leading context of the next is shown **once**, between them — repeating it
    would read as though the code appeared twice.
  - **An inline view** of the whole file, conflicts tinted in place, with a
    stripe marking which one is in hand and arrows to step between them. Both
    views act on the same choices, so switching between them changes nothing but
    the framing. The file is rendered when a choice changes rather than every
    frame, so a long one costs nothing to scroll.

### Fixed

- The conflict parser keeps every marker line verbatim, so rendering a file with
  nothing resolved returns the bytes it was read from — CRLF, spacing and all.
  That round trip is what makes writing the file back safe, and it is the
  property the tests are built around.
- A stray `<<<<<<<` line — a file documenting how conflicts look, say — is
  treated as content rather than swallowing the rest of the file, and a real
  conflict below it is still resolvable.

### Added

- **The write path.** Mutations run the `git` binary rather than reimplementing
  the operation, so credential helpers, hooks, filters and `.gitattributes` keep
  working and jellygit can never disagree with the terminal in the next window.
  Working-tree status is read the same way, for the same reason: it has to agree
  exactly with the writes above it. Blobs, trees and history stay on gitoxide.
  - **A Changes screen**: staged and unstaged halves of the working tree, a
    checkbox per file to move it between them, stage-all and unstage-all,
    discard behind a confirmation, and a message box with the summary budget and
    <kbd>⌘</kbd><kbd>↵</kbd>.
  - Working-tree diffs, drawn by the same renderer as the commit view — `HEAD`
    against the index for a staged file, the index against the file on disk for
    one that is not.
  - **Branches**: create from the selected commit or `HEAD`, check out, delete,
    and delete-if-unmerged, from the sidebar.
  - **Remotes**: fetch, push, and a pull that fast-forwards.
  - A status bar carrying the current branch, what is staged, what is
    conflicted, and the last thing that happened.
- git runs with `GIT_TERMINAL_PROMPT=0`: a GUI has no terminal to prompt on, so
  a fetch needing a password fails visibly instead of blocking forever behind a
  prompt nobody can see. Credential helpers still run.

### Changed

- The diff renderer moved out of the commit detail into its own module, so the
  commit view and the Changes screen draw the same picture from the same code.
- The refs sidebar is the width the design system asks for. It had been sizing
  itself to its content, and because the labels inside truncate, it collapsed to
  about half that and elided every branch name.

### Known limitations

- Fetch, push and pull act on the first remote configured. Choosing between
  several is worth a menu once anything here has more than one. *(Resolved by
  the remote picker, above.)*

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

# Changelog

All notable changes to this project are documented here.

The format follows [Keep a Changelog], and the project adheres to
[Semantic Versioning].

## [Unreleased]

## [0.3.0] - 2026-12-24

jellygit is drawn with GPUI now, not egui: the same screens and design on a
new engine, with the egui app kept on the `egui-final` branch. Around the
port, history got the operations it was missing — rebase onto a commit,
rewording any commit on the branch, a force push that asks first, a
right-click menu on every row — and the Changes screen learned to pick
several files at once. Submodules come down with a clone and have a menu of
their own, a new tab starts on the recent repositories, and a refresh on a
repository with a dozen submodules went from seconds to a fifth of one.

### Added

- **Rebase the current branch onto a commit or a branch.** "Rebase onto…" in
  the commit detail, and "Rebase <branch> onto this" on branches in the
  sidebar. It asks first, and a collision lands on the Conflicts screen.
- **Reword a commit.** "Edit message…" gives any commit on the checked-out
  branch a new message. Nothing is checked out; the commits after it are
  replayed on top, which cannot collide since no tree changes.
- **A force push, offered when the remote refuses a push.** Push is a split
  button with Push and Push forced, and the palette has Push forced too.
  Forced means `--force-with-lease`: commits pushed since the last fetch are
  refused rather than overwritten unseen.
- **A right-click menu on history rows**, with the actions the commit detail
  offers: check out, revert, cherry-pick, edit message, tag, reset, rebase
  onto, new branch, copy hash.
- **Pick several files in Changes.** Ctrl+click adds or drops one,
  Shift+click takes a range; the right-click menu stages, unstages or
  discards all of them, and "Discard N…" appears once more than one is
  picked.
- **Refs grouped by prefix, and hidden from the history.** Branches, each
  remote's branches and tags fold into folders split on `/`. An eye on a
  ref, a folder, Tags or a remote keeps them out of the history; the
  checked-out branch cannot be hidden. What is hidden is remembered per
  repository, in jellygit's own config rather than the repository.
- **Pull, rebase and merge stash uncommitted work and put it back.** A
  collision is left in conflict, with the work kept as a stash.
- **Diffs scroll sideways, or wrap.** A Wrap toggle in the Changes header and
  over the commit detail's diff, one remembered setting for both.
- **Select and copy in diffs**, and in the commit header.
- **Hovering a graph line names its branch**, or the merge that brought a
  deleted branch in. Hunk headers carry the enclosing function.
- **A stash opens in the detail pane** like a commit. Stashing can take only
  what is staged.
- **Tabs keep their scroll and selection**, across switching and restarts,
  and the window opens where it was closed.
- **A tab brought forward after a while fetches**, when its last fetch is
  more than 15 minutes old — one from a terminal counts. The fetch runs on
  its own thread, so diffs no longer wait for the remote.
- **The working-tree column resizes** by dragging its edge; a double-click
  puts it back.
- **Submodules in diffs and conflicts.** A commit that moved a submodule
  diffs as `Subproject commit <id>`; a collision on one offers either side,
  or what is checked out inside it.
- **A clone brings its submodules down too.** On by default, with a box on
  the Clone screen and a switch in Settings to leave them. They are cloned
  once the repository itself is down, so a submodule that cannot be reached
  is reported beside the finished clone instead of undoing it.
- **A right-click menu on submodules.** On one: open it in a tab, clone it,
  update it to the commit recorded here or to its upstream's latest, sync its
  URL from `.gitmodules`, copy its path or URL, show it in the file manager,
  or deinitialize it. On the Submodules heading: the same for all of them.
- **Asked before what cannot be undone.** Deleting a branch that is not
  merged, and deinitializing a submodule along with the changes in it, each
  open a dialog first.
- **The jellyfish as the window and executable icon**, on every platform.

### Changed

- **jellygit is drawn with GPUI now, not egui.** The same screens and the
  same design, with the work under the UI — the worker, settings, the session,
  search, the palette's commands — in a crate of its own, `jg-app`. Settings,
  the session and the recent list carry over. The egui app as it last was is
  kept on the `egui-final` branch. Building it needs Rust 1.100, and on
  Linux the xcb, xkbcommon-x11, Wayland, fontconfig and freetype headers.
- **A refresh is much cheaper.** Independent git runs start together instead
  of one after another, repeated refreshes fold into one so a diff you
  clicked is not queued behind them, and the status leaves submodules' insides
  to their own request: on a repository with a dozen submodules, from 2–7s
  to about 0.2s.
- **A new tab starts empty.** The tab strip's `+`, Ctrl+T and the palette's
  "New tab" bring up a tab with nothing open, whose welcome lists the
  recent repositories beside Open and Clone; one already open in another tab
  is brought forward instead. The repository screen's "Open repository…"
  button is gone — Ctrl+O still opens a folder.
- **The pointer turns to a hand over what can be clicked**: buttons, toggles,
  the tab strip, the recent list, the navigation and the stage boxes. Rows
  that select keep the arrow, and so does a button that is switched off.
- **Commit search looks into message bodies** as well as summaries.
- **Dialogs close on Escape, or a click beside them**, and open with the
  cursor in their first box.
- **Dependencies brought up to date**: gpui-kit 1.1, gix 0.91, notify 9 and
  resvg 0.51. gix 0.86 could no longer be resolved from a clean lockfile,
  since a crate it needs has had every compatible release yanked.

### Fixed

- **A failed write is reported.** A rejected push, a refused checkout or a
  branch delete git declined each looked like it had worked: the reload
  after it cleared the error in the frame it arrived.
- **A remote branch checks out as a local one**, as `git switch` does,
  instead of leaving HEAD detached; and a checkout takes its submodules with
  it.
- **Children come before parents in the history.** Commits made in the same
  second — a rebase or a script makes whole runs of them — could be drawn
  upside down.
- **Changes close together no longer repeat their context**, which made the
  diff view refuse the patch and show "No changes to the text."
- **The Submodules panel follows work done inside a submodule**: a commit or
  reset in one now refreshes the repository around it.
- **Settings can be closed where it is.** A close button on it, and Escape,
  go back to the tab under it; Clone's Back is there over a repository too,
  not only on the welcome screen.
- **A failed clone no longer deletes a folder that was there before it.** Only
  a folder the clone made itself is taken away again.

## [0.2.0] - 2026-09-24

Mostly about living in the app rather than visiting it: several repositories
open at once in tabs, a repository that notices its own changes instead of
waiting to be refreshed, a welcome screen to start from, a command palette, and
a refs sidebar that holds a real number of branches. A large repository opens
about eight times faster than it did.

### Added

- **The refs sidebar scrolls, and its sections fold.** In a repository with a
  few dozen branches the list ran off the bottom of the window and under the
  stash card, with no way to reach what was below.
  - **`BRANCHES`, `REMOTES`, `TAGS` and `SUBMODULES` each carry their own icon
    and a chevron, and clicking the heading folds that list away.** Which ones
    are folded is remembered between runs — the section most worth folding, a
    `REMOTES` with four hundred branches under it, is one you fold once and
    mean for good. It is the only thing in the settings file with no control on
    the Settings screen, because the heading itself is where anyone would look
    for it.
  - **The screen switch and the stash card stay put**; only the lists between
    them move.

- **A window with nothing open shows a welcome screen.** A first run, a window
  whose last tab was closed, and `jellygit` started on its own all land on the
  same screen: what it is, the two ways in — **Open a repository…** and **Clone
  from a remote…** — and the list of what was opened before, one click each.
  - **The recent list is shared with the Clone screen** rather than drawn
    twice, and both now read a path as a name and a place: `jellygit` in
    `/mnt/work/Projects/tdev`, not the whole path in one grey run. Home is
    written `~`, by directory rather than by characters, so a `/home/mel` next
    door to a home of `/home/me` is left alone.
  - **The Clone screen has a way back.** Reaching it from the welcome used to
    be a room with no door: the sidebar's screen switch is not drawn for a tab
    with no repository in it, so nothing but the command palette got you out.
  - The empty sidebar is gone from a tab with nothing in it. It held one line
    of text — "No repository open." — which the screen beside it was already
    saying, and a column of it pushed every centred form off the middle of the
    window.

- **A folder that is not a repository offers to become one.** Opening one used
  to put a red `no git repository at …` bar over an empty window, which is a
  complaint rather than an answer. It now shows what it found and a **Create a
  repository here** button, with a line saying what that will do — `git init`
  adds a `.git` directory and touches nothing already in the folder.
  - **The first branch is called `main`**, and the name is a setting —
    Settings → General → *First branch of a new repository*. **Cleared, git
    decides**, out of its own `init.defaultBranch`, so anyone whose answer is
    different is not stuck fighting a client that only has one.
  - Creating one where a repository already exists is refused rather than run:
    it is harmless in git, but it would report "created" about a repository
    that already has history in it.
  - It is a state with an action, not a failure, so it does not go to the error
    bar. Saying it twice — once in red, once as an invitation — reads as two
    different problems.

- **Submodules are legible, and open in a tab.** They were never broken — a
  submodule showed up as a modified file called `vendor/lib` whose diff was the
  two `Subproject commit <sha>` lines git actually stores — but nothing said it
  was a submodule, and one distinction was being thrown away.
  - **A `SUBMODULES` section in the sidebar**, listing what `.gitmodules` names,
    with what each one is doing: *moved*, *changes inside*, both, or *not
    cloned*. A submodule that has never been cloned is still listed, because
    that is the state most worth being told about — the directory is simply
    empty, and nothing else on screen explains why.
  - **Clicking one opens it as its own tab.** Everything else about a submodule
    is somebody else's repository, and the app already knows how to show one of
    those. Its own history, branches, working tree and detached `HEAD` all work
    as they do anywhere else.
  - **The status no longer collapses a submodule to `M`.** `git status` reports
    it as `S<C><M><U>` — the pointer moved, tracked content inside was
    modified, there are untracked files inside — and jellygit was reading only
    the first two characters of the record. Those mean different things:
    committing records the pointer and nothing else, so work left inside a
    submodule is work the commit will not carry, and a pointer moved to a
    commit nobody has pushed is a repository only your machine can check out.
    The row spells all of it out on hover.
  - **`+1 −1` is gone from a submodule row**, replaced by the word *submodule*.
    That count was real — it is the gitlink's two lines — but reading it as
    "one line changed" is worse than reading nothing.
  - Not included, and on the backlog: `submodule update --init`, `sync`,
    recursive clone, and adding one. This release only reads.

- **The repository is watched, so Refresh is no longer something you have to
  remember.** A file edited in another window, a branch moved in a terminal, a
  fetch someone else's script ran — all of it shows up on its own, within about
  a quarter of a second.
  - **A change is classified before anything is read back.** Most of what a
    repository writes means nothing on screen: a fetch writes tens of thousands
    of loose objects, and every git command takes and drops a `.lock`. Only the
    index, the refs, `HEAD` and the in-progress markers mean anything, and only
    the refs mean the *history* has to be walked again rather than just the
    status.
  - **A burst is one refresh, and sustained churn is two a second at most.**
    Events are coalesced over a quiet window, with a floor under how often a
    refresh can happen at all. Handling an event costs about 3µs, so a build
    writing a couple of hundred files a second is not something the app
    notices.
  - **Filtering by `.gitignore` was considered and deliberately dropped.** It
    would cost either a dependency or a partial reimplementation of git's ignore
    rules, and the thing it buys is a few milliseconds — while getting it subtly
    wrong would mean missing a change somebody made, which is the one failure
    this must not have.
  - **The selection now survives the history being read again.** It always
    should have, but nothing re-read the history unprompted before, so it never
    showed: a fetch in another window would have closed whatever commit was
    being read. The commit is found by id rather than by row, because a commit
    made in the meantime shifts every row below it.
  - Watching can be turned off under Settings → Performance. It costs one
    inotify watch per directory on Linux — 2,661 for this repository — and a
    working tree can be large enough to exhaust what the kernel allows. Where
    that happens the Settings screen says so and the Refresh button still works.

- **Several repositories open at once, in tabs.** Each keeps its own history,
  working tree, selection, search, screen and dialogs, so switching between two
  is switching between two pieces of work rather than reloading one.
  - **A tab owns its own worker thread**, and that is the point rather than a
    detail. A reply can only arrive on the channel of the tab that asked for
    it, so a slow history walk finishing in a background repository cannot land
    in the foreground one. A shared worker would have to route replies by id
    and would get that wrong exactly once, silently.
  - **The tabs come back on the next run**, from a `session` file beside the
    recent list. Anything that has stopped being a repository since is dropped
    without comment — coming back to one missing tab is a smaller surprise than
    a dialog about a path nobody remembers opening.
  - **Opening a repository already open brings it forward** rather than opening
    it twice. Two tabs on one repository would be two workers with two ideas of
    the status, and whichever you happened to be looking at would win.
  - **Closing the tab in front moves to the one on its right**, except at the
    end, where the left neighbour takes over. Closing a tab *behind* the
    current one leaves you where you are — the case that is easy to get wrong
    and impossible to see in a screenshot, so it has a test.
  - Closing the last tab leaves an empty one, which is the no-repository state
    the app already had rather than a fourth case.
  - <kbd>Ctrl</kbd><kbd>T</kbd> opens another, <kbd>Ctrl</kbd><kbd>W</kbd>
    closes this one, and both are in the command palette.
  - The bar is drawn in the design system's idiom — the surface colour, and the
    same accent rule the sidebar puts on the row you are on — but not from it:
    it has no tabs, only a sidebar chooser that shows one repository at a time.

- **A command palette**, on <kbd>Ctrl</kbd><kbd>K</kbd>. The design system names
  it once — a `Command palette ⌘K` hint in the status bar — and specifies
  nothing else about it, so the shape is this port's.
  - **Matching is by subsequence, not substring**, which is the thing a palette
    is for: `gth` finds *Go to History*. Subsequence matching alone matches far
    too much, so the ranking does the real work — a character landing at the
    start of a word scores most, one following the last match nearly as much,
    and matching early breaks the tie. That is why `fe` finds *Fetch* before
    *Refresh*, and `nb` finds *New branch…* before *Number*.
  - **Every local branch is in it**, which is the reason a palette beats the
    sidebar on a repository with sixty of them. The group is matched too, so
    `branch` finds all of them — at a discount, so it does not bury
    *New branch…* under every checkout.
  - Fetch, pull, push, refresh, stash, the five screens, the three history
    scopes, the theme and the search box are all reachable by name. Every one
    routes to the same call the control on screen makes, so there is one path
    to each and not two to keep agreeing.
  - <kbd>↑</kbd><kbd>↓</kbd> move and wrap, <kbd>↵</kbd> runs, <kbd>Esc</kbd>
    closes. The keyboard's row is filled and the pointer's is not, so moving
    the mouse across the list never makes it unclear what <kbd>↵</kbd> would
    run.
  - The status bar carries the hint, which is the only way anybody finds out
    the shortcut exists — and clicking it opens the palette too.

- **`All / Local / Remote` over the history**, the segmented control the design
  system puts in the History panel's header. The title says how much is showing
  — `History · 1,204 shown` — which is now a fact rather than decoration.
  - **It narrows the walk's roots, not the commits that come out of it**, and
    that distinction is the whole reason it is allowed to exist where the
    search is not. Lanes come from parent links, so dropping a commit whose
    child is still listed makes that child a false root and the graph draws a
    history that never happened. Walking from a *subset of refs* has no such
    problem: what comes back is a complete history of those refs, parents and
    all — a smaller true graph rather than a punctured one. There is a test
    that every commit's parents survive every scope.
  - **Local is local branches and HEAD; Remote is remote-tracking branches.**
    HEAD is added on its own rather than left to the branch it sits on, because
    a detached HEAD has no branch and is exactly the line of development a
    local view must not lose. Remote leaves HEAD out: the point of that view is
    what the server has, and this checkout is not it.
  - **A tag is a root only under All.** It marks a line of development rather
    than being one — and a tag pointing at something no branch reaches is
    precisely what All is there to keep visible.
  - Changing the scope drops the selection and the search, because both are row
    numbers into a list that is about to be replaced.
  - Not saved between runs, like the remote picker. A view narrowed three days
    ago and forgotten is a repository that looks like it has lost commits.

- **The sidebar has a section per remote, and remotes can be managed from it.**
  - **One heading per remote, named after it**, in place of the single
    `REMOTES` list — and every branch under it drops the prefix it shared with
    all the others: `feature/x`, not `origin/feature/x`, which was a third of a
    narrow sidebar spent saying the same word down the column. A heading is
    shown as the remote is written rather than capsed like a section label,
    because it is a name someone may have to retype.
  - **What the name means is decided by the remotes git has**, not by the first
    slash: both `origin` and a remote called `origin/mirror` are legal, so the
    longest configured name that fits wins. A tracking branch left behind by a
    remote that was removed without pruning still appears, under the name it
    carries.
  - **Add, change the URL, rename and remove**, from the heading's own context
    menu — and an **Add a remote…** row under the last of them, which is the way
    in when there are no remotes at all and so no heading to right-click. The
    URL dialog opens on the URL in force, and a rename on the name, because
    most of both are corrections rather than replacements. Removing asks first.
  - **A remote that has had nothing fetched from it is still drawn**, so a
    remote just added is somewhere to be seen and corrected.
  - **Which remotes are folded is remembered by name**, as the fixed sections
    already were. The old `remotes` key in the settings file is ignored — that
    one heading no longer exists.
  - **`origin/HEAD` is no longer listed.** It is the remote's idea of its own
    default branch, and under the remote's own heading it read as a branch
    called `HEAD` above the real ones, once per remote.

### Changed

- **Started with no argument, jellygit no longer opens the current
  directory.** It used to, so that running it from inside a repository just
  worked — but a window started from a launcher, a dock or a desktop file
  inherits whatever directory *that* was in, which meant opening a repository
  nobody chose, or a *No repository here* offer about `$HOME`. With no argument
  it now comes up on whatever was open last time, or on the welcome screen.
  **`jellygit <path>` is unchanged**, including the walk upwards to the
  repository root and the offer to create one where there is none.

- **A tab, and the recent list, now name the repository that opened rather than
  the folder you picked.** git discovers a repository by walking *upwards*, so
  opening `repo/crates/jg-git/src` opens `repo` — and a folder picked one level
  too deep, or a path typed on the command line, makes that an ordinary thing
  to do rather than a mistake. The tab used to be titled `src` while everything
  in it was `jellygit`, and the recent list filled up with subdirectories.
  - **The status bar says when that happened**: *Opened the repository above it,
    at /path/to/repo*. Once, where "what just happened" is already said — not a
    banner, because this is how the app is normally started and a warning that
    fires every time is one nobody reads.
  - Adopting the root can reveal that another tab is already on that
    repository — opening `repo/src` while `repo` is open — and the two are now
    merged into one. Two tabs on one repository would be two workers with two
    ideas of the status, which is exactly what opening already refused to do
    when it could tell.

- **A large repository opens about eight times faster: 628ms to 81ms on odoo at
  a hundred thousand commits.** History is now walked for its *shape* first and
  read for its *words* afterwards. The walk hands back ids and parent links —
  everything the graph is drawn from — and gitoxide reads those out of the
  commit-graph file in 44ms; decoding every commit's summary and author was the
  other 550ms, and none of it was needed to put a picture on screen.
  - **The first 2,000 commits still arrive decoded**, so a repository that size
    or smaller behaves exactly as it did before and never shows an intermediate
    state. It costs 18ms on the way to the window.
  - **The rest is read on the worker, a chunk at a time**, while the app is
    already usable. A row whose text has not landed draws a bar where its
    summary and author go — a blank row reads as a commit with no message,
    which is a different thing.
  - **Scrolling moves where the reading is happening**, so jumping to the
    middle of a long history fills what you are looking at rather than making
    you wait for everything above it. The rows skipped past are still read, once
    it has been round.
  - **A search knows the difference between "does not match" and "not read
    yet".** Rows are judged again as their text arrives, and the count carries a
    *still reading* note until it is complete — "no matches" out of a history
    half of which has not been read is not an answer. A commit is findable by
    hash from the moment the graph is drawn, since that is the one thing every
    row has.
  - Each walk is stamped, and text arriving for a walk that has since been
    replaced is dropped. Row numbers only mean something within the walk they
    were measured against; a chunk in flight across a fetch would otherwise
    write summaries onto the wrong commits.

- **`SegmentedControl` moved into the shared widget layer** now that a third
  screen wanted one, and it is the design system's own: a sunken track with the
  chosen option raised out of it, rather than a run of `selectable_label`s.
  - **It lays itself out left to right explicitly.** Two of its three call
    sites sit in right-to-left layouts, where inheriting the caller's direction
    renders `Remote | Local | All`. The Settings screen had been working around
    exactly this by reversing its options before drawing them; that workaround
    is gone.

### Fixed

- **The Settings screen's rows were padded down the page and not at all across
  it, in a column that stopped short of the panel.** A row took 77px to say 35px
  of text — the design's `--sp-5` above *and* below it, with egui's own vertical
  gap added on top three times over — so four settings filled a screen. The
  content sat against the panel's left border with the column capped at 660px,
  which left every control stranded mid-panel with a hand's width of empty
  surface beside it. Rows take 57px now, the body is inset like every other
  form in the app, and a row runs the width of the panel: title at one edge,
  control at the other.

- **The commit detail's diff column was about 100px wide.** Docked at the right
  at its own default width of 380, the file list took 260 of it and the diff
  beside it was left showing line numbers, a stripe and roughly one character of
  code. The list now stands *over* the diff whenever the pane is too narrow to
  hold both — under 680px — and beside it when there is room, which is the
  shape the pane has docked along the bottom of the window.

- **The commit detail pane and the diff had no body padding**, so the title, the
  author line and the message ran into the panel's border on both sides, and the
  diff's line numbers sat against it. The rule the app already had — a list runs
  to the panel's edges, anything else is inset — was simply not applied to
  either. Everything above the rule in the commit pane is inset now; a diff
  keeps its tint running edge to edge, as a diff should, and insets what is
  *written* on it: the numbers, the code, the pick tick and the stage button.
  Long lines are clipped where the padding starts rather than at the frame, so
  they no longer run under the border or the scrollbar.

- **A branch in the sidebar grew when the pointer crossed it, stepping every
  section below it down.** The rows were `ui.selectable_label`s, and egui gives
  a button *without* a frame two pixels less height than the same button with
  one — a selectable label has no frame until it is selected or pointed at, and
  this app's style, unlike egui's own, draws a border in the inactive state
  that the padding is reduced for and then never painted. So `TAGS` and
  everything under it twitched down two pixels as the pointer moved over
  `REMOTES`. The refs and submodules are drawn by hand now: one chip, one
  height in every state, only the fill changing.

- **The refs list ran under the stash card instead of scrolling.** The card was
  drawn after the list, but a `ScrollArea` takes the height available when it is
  created — so the list was given the whole panel and the card laid out on top
  of its last row. The card is reserved first now. It read as the sidebar
  refusing to scroll at all, which is what it was reported as.

- **A branch was drawn in the colour that means "added".** Lane 6 was
  `#17A85F` on light and `#34D07E` on dark — not merely close to the success
  green and the diff's add stripe, but the same bytes. It is now a lime,
  `#93B901` / `#BBE139`, which stands 157 and 135 clear of the nearest green.
  The commit detail pane is where this read wrong: it puts a ref badge and an
  avatar directly above a file list of green `+N`.
  - **`graph.css` claimed more than the ramp could deliver**, and the claim has
    been corrected in the design system rather than worked around here. It said
    the ramp was chosen "for distance from the add/delete green + red used in
    diffs". The red half is not achievable: lanes must be light enough to read
    on their own background, which pins them to a narrow lightness band; the
    diffs claim the green and the red; eight hues over what is left then
    collide with each other. Holding every lane 25 (CIEDE2000) from every diff
    colour fails on both themes, and the best ramp that holds 22 is muddy.
  - So lane 2 (coral) still sits 8.7 from the diff's `−` text on dark and lane
    4 (pink) 13.9, and that is accepted rather than overlooked. A warm lane near
    a red stays readable; a lane that *is* the green does not.
  - Two tests now hold the line that was drawn: no lane may be a semantic
    colour, and no lane may come within 80 of any green.

## [0.1.0] - 2026-08-21

The first release. jellygit reads a repository, writes to it, and draws the
branch graph that was the reason for starting: a commit holds its lane along its
first-parent line, merged-in branches arrive as diagonals, and everything else
runs straight down.

Everything below is new, because nothing came before it. Bugs found and fixed
between the first commit and this one are not listed — no release ever carried
them, and a changelog is for what changed between the versions people have.

### Added

- **The commit graph** (`jg-graph`). Each commit is assigned a lane and the
  segments to paint around it are emitted with it. Pure and pixel-free, so the
  layout runs over a whole history once and is redrawn at any zoom without being
  recomputed.
  - The palette is **8 lanes**, matching `tokens/graph.css`.
  - HEAD is drawn as a haloed node, and hovering a row fades every branch line
    but the one it sits on.
  - The commit list is virtualised and painted in fixed columns — short hash,
    author, relative age (`2h`, `5mo`) — so the eye can scan down them.
    Selection is a jelly fill plus a rule inside the left edge rather than a
    border around the row.

- **Repository reads over gitoxide** (`jg-git`). Discovery, HEAD, refs peeled to
  commits, a newest-first walk from every ref, a commit's changed files against
  its first parent, and per-file diffs with hunk elision and binary detection.
  Diff lines carry 1-based numbers per side, so both gutter columns can be
  printed with a jelly fill and a saturated stripe marking each change.

- **The write path.** Mutations run the `git` binary rather than reimplementing
  the operation, so credential helpers, hooks, filters and `.gitattributes` keep
  working and jellygit can never disagree with the terminal in the next window.
  Working-tree status is read the same way, for the same reason: it has to agree
  exactly with the writes above it. Blobs, trees and history stay on gitoxide.
  - **A Changes screen**: staged and unstaged halves of the working tree, a
    checkbox per file to move it between them, stage-all and unstage-all,
    discard behind a confirmation, and a message box with the summary budget and
    <kbd>⌘</kbd><kbd>↵</kbd>.
  - Working-tree diffs drawn by the same renderer as the commit view — `HEAD`
    against the index for a staged file, the index against the file on disk for
    one that is not.
  - **Branches**: create from the selected commit or `HEAD`, check out, delete,
    and delete-if-unmerged, from the sidebar.
  - A status bar carrying the current branch, what is staged, what is
    conflicted, and the last thing that happened.
  - git runs with `GIT_TERMINAL_PROMPT=0`: a GUI has no terminal to prompt on,
    so a fetch needing a password fails visibly instead of blocking forever
    behind a prompt nobody can see. Credential helpers still run.

- **Staging a hunk at a time.** Each hunk carries its own **Stage** — or
  **Unstage**, on the staged side — so an unrelated fix caught in the same file
  no longer has to be committed along with everything else.
  - The patch is git's own. `git diff` prints it, jellygit splits it into hunks,
    and the chosen parts are reassembled and fed back to `git apply --cached`.
    Building it out of the app's own diff type would mean inventing the parts
    that type discards — the `index` line, `\ No newline at end of file`, rename
    headers — and a patch git printed is a patch git will accept. The pane draws
    the patch it stages from, so the hunks on screen and the hunks being staged
    cannot disagree.
  - Only the index moves. The file on disk is what the user is looking at, and
    staging has never been a reason to rewrite it.
  - **Single lines.** Clicking a changed line picks it out; the hunk's button
    then reads **Stage 2** and acts on the selection. This is the case
    whole-hunk staging cannot express: two unrelated edits close enough together
    that git puts them in one hunk. Unstaging is the mirror image, and the
    difference is not cosmetic — staging leaves an unchosen *removal* as context
    and drops an unchosen addition; unstaging leaves an unchosen *addition* as
    context and drops the removal. Whichever side the index is on has to be left
    intact.
  - A hunk carrying `\ No newline at end of file` against a changed line is
    offered whole only. Taking half of that change would need the file's last
    line both to end the file and to be followed by another.

- **Per-file line counts**, `+42 −8` at the end of every file row. In the
  working tree they come from `--numstat`, for the same reason the status does;
  in a commit's file list they are counted from the same `diff_blobs` the diff
  pane draws from, so the number beside a file and the picture behind it cannot
  disagree. Staged and unstaged counts are kept apart, because a file staged one
  way and edited again since has a different count on each side.
  - **An untracked file counts as entirely added.** `git diff` says nothing
    about a file it does not know, and a row with no count beside rows that have
    one reads as broken rather than as new. Counting it means reading it, so
    files over 1 MB are left uncounted, and so are all of them once there are
    more than 200 — a list that long is not being read row by row.

- **Stash.** A **Stash** control on the Changes screen puts the working tree
  aside, with a name and a choice about untracked files; the pinned card at the
  foot of the sidebar says how much is put away and opens the list, on
  <kbd>⌘</kbd><kbd>S</kbd>. **Pop**, **Apply** and **Drop** per entry.
  - Stashing a clean tree reports "nothing to stash". git exits successfully
    having done nothing, which would otherwise read as "your work is safely put
    away" when there was no work.
  - **A stash that collides is not a failure**: the work lands in the tree with
    markers around it and the Conflicts screen opens on it. git keeps an entry it
    could not apply, and so does jellygit — dropping it would destroy the only
    copy of that work.

- **Amend.** A checkbox by the commit button replaces the last commit instead of
  adding one, filling the message in from `HEAD` so a typo can be corrected
  where it is read.
  - Amending needs nothing staged: rewording on its own is a normal thing to
    want, and refusing it would mean reaching for the terminal.
  - The message is only filled in when the box is empty, so ticking it never
    overwrites something already typed. The original author is kept, since
    rewording somebody else's commit must not quietly claim it.

- **Conflicts.** A stopped merge, rebase, cherry-pick or revert is recognised
  for what it is, shown with what it was applying and how far it got, and
  resolvable without leaving the app.
  - Each conflict is shown **hunk by hunk, both sides together**, with take
    ours, take theirs and take both per hunk, and take-all for a whole file.
    Clicking the side already taken puts the hunk back — the only way to change
    your mind once a resolution has reached disk.
  - Resolution works on the **markers in the working-tree file**, not the index
    stages, so it is the same file the user's editor sees and a half-resolved
    file stays half-resolved in both. It also allows per-hunk choices, which
    `git checkout --ours` cannot express: that takes the whole file.
  - A file is staged only once **every** hunk has an answer, so a partly
    resolved file cannot be committed by accident. A conflict with no markers to
    choose between — a binary file, or one side deleting it — offers the whole
    side instead.
  - **Abort** and **Continue** for whichever operation stopped, with continue
    held back until nothing is conflicted. `--continue` runs with a no-op
    editor: a GUI has no terminal to open one on.
  - **Each conflict is shown with the code around it**, three untouched lines
    either side, with the stretches between elided. A run short enough to be the
    trailing context of one conflict *and* the leading context of the next is
    shown **once**, between them — repeating it would read as though the code
    appeared twice.
  - **An inline view** of the whole file, conflicts tinted in place, with a
    stripe marking which one is in hand and arrows to step between them. Both
    views act on the same choices.
  - The parser keeps every marker line verbatim, so rendering a file with
    nothing resolved returns the bytes it was read from — CRLF, spacing and all.
    A stray `<<<<<<<` line, in a file documenting how conflicts look, is treated
    as content rather than swallowing the rest of the file.

- **Pull asks instead of refusing.** A branch that has moved on both sides is the
  common case. The fetch happens, and then the two histories are put to the
  user: **rebase and fast-forward**, **merge**, or **cancel**.
  - Nothing is written before the answer — not even the fetch's effect on the
    branch — so cancelling leaves the repository exactly as it was.
  - What gets integrated is the commit the dialog described, **by id**. A fetch
    in between moves `FETCH_HEAD`; it must not quietly change what was agreed to.
  - A merge records `Merge origin/main into main` rather than git's
    `Merge commit 'b06ac7f'`, which is what merging by id would otherwise leave
    in the history.

- **What can be done to a commit**, in the row at the foot of the detail pane —
  **Check out**, **Revert**, **Cherry-pick**, **Tag…**, **Reset…** and **Copy
  hash**.
  - **Revert and cherry-pick are not asked about; reset and tag are.** Both of
    the first two only ever *add* a commit, so the way out of a mistaken one is
    another click. Reset moves a branch off work, and a tag is a name other
    people may fetch.
  - **A merge is reverted against its first parent.** git refuses one without
    being told which side to keep, because in general there is no answer; in a
    history view there is only one, and it is the line the commit already sat on.
  - **Reset asks in sentences, not in modes.** Three buttons — keep staged, keep
    unstaged, discard — each saying what happens to the work. Only the third
    loses anything, and only the third is drawn as destructive.
  - **A tag's message decides its kind**, so there is no switch for it: given
    one, git writes a tag object carrying an author and a date; without one the
    name is a bare pointer. Never `--force` — a name already taken comes back as
    git's own refusal rather than quietly moving a ref somebody may have fetched.
  - **Delete tag** on the sidebar's tag rows, which notes that a tag already
    pushed stays on the remote until it is deleted there too.

- **Searching the history.** A box in the toolbar finds a commit by summary, by
  author, or by the start of its hash, with <kbd>Ctrl</kbd><kbd>F</kbd> to reach
  it, <kbd>↵</kbd> and <kbd>⇧</kbd><kbd>↵</kbd> to walk the matches in either
  direction, and <kbd>Esc</kbd> to stop.
  - **It marks rows rather than removing them.** Filtering works on mock commits
    because they carry their lane as a property; real lanes come from parent
    links, so a filtered list would have to be laid out again over the subset and
    a commit whose parent had been filtered out would come back a *root*. The
    graph would draw a history that never happened. Non-matching rows fade
    instead.
  - **A match is a selection.** Stepping to one opens the commit as clicking it
    would, and brings it to the middle of the window rather than an edge.
  - A hash matches only from its **start**. Anywhere-inside would have `abc`
    hitting a thousand commits in a large repository.

- **Remotes**: fetch, push, and pull, acting on the remote named beside them,
  with a picker where more than one is configured.
  - **The default is git's own**: the checked-out branch's upstream first, so a
    branch tracking a fork is worked against the fork; then the only remote there
    is; then `origin`.
  - **With a single remote there is no picker.** The name goes on the buttons'
    tooltips instead — *Push main — origin* — so where a click is about to send
    work is always readable.
  - **A choice lasts as long as the window and no longer.** Recording it in the
    repository's config would be jellygit quietly changing what a plain
    `git push` in a terminal does.

- **The Clone screen.** A remote URL, where it should land, and the clone itself
  with progress as git reports it.
  - **The count, not just the bar** — and the *phase* with it, because git's
    phases each have their own total and 100% of *Counting objects* is not
    nearly done.
  - **Cancel** stops the clone and takes the half-made directory with it, so the
    next attempt does not fail for a second reason.
  - **The destination is proposed from the URL** — `…/owner/repo.git` offers
    `repo` — under the directory the repositories already opened live in. Never a
    bare relative name: `git clone` resolves one against the directory it was run
    from, and a window has no such directory to speak of.
  - **A failure shows what git said**, minus the narration around it.
  - **Recent repositories**, the one thing jellygit keeps between runs — a list
    of paths at `<config>/jellygit/recent` and nothing else.
  - **Browse** reads what it is given: a folder that is already a repository is
    opened, any other becomes the place to clone into.

- **The Settings screen.**
  - **Only settings that do something.** A control wired to a preference nothing
    reads is a lie told in the interface. What is there: how a pull reconciles a
    divergence, whether a fetch prunes, context lines in a diff and around a
    conflict, which conflict view opens first, theme, graph row height, where the
    commit detail opens, the history window, how untracked directories are
    listed, and the two thresholds that decide when a `+/−` count is not worth
    reading a file for.
  - **Stored as `key = value` lines** at `<config>/jellygit/settings`, which is
    the shape git's own config has: readable, diffable, and editable by hand.
    Unknown keys are ignored and missing ones take their default, so a file
    written by any build loads — that is the whole compatibility story, and why
    there is no version field.
  - Changing the diff context clears the cached diffs and re-reads, so the
    setting applies to what is already on screen.

- **The Jellygit design system**, ported to Rust as a token layer: colour ramps
  with semantic aliases resolved per theme, a 4px spacing scale, the type ramp
  and the chrome metrics. **Light and dark are both implemented** and switchable
  from the toolbar.
  - Hanken Grotesk and JetBrains Mono are vendored at regular, medium, semibold
    and bold (676 KB total, both OFL). egui cannot load fonts from a CDN and does
    not synthesise weights, so each face is embedded and registered as its own
    family.
  - **The design system's icons**, all 23, rendered from its own path data as SVG
    assets through `resvg`. This is the one place the port reaches for a library
    instead of a `Painter`: a line or a circle would be a few lines of code, but
    the gear, the folder and the tag are bezier paths that would be copied wrong
    sooner or later, and copied wrong is invisible until somebody looks. They are
    stroked white and tinted at the call site — egui tints by multiplying and
    white is the identity — so one asset serves every colour.
  - **`Button` with its four variants and two of its three sizes**,
    `IconButton`, `Badge`, `RefLabel` with its glyph and `HEAD` suffix, `Avatar`
    drawing an author's initials in a lane colour from the design's own hash of
    the name, and the sidebar row.
  - **`Panel`**: a bordered, rounded surface with a title bar and its actions at
    the right, with the 8px gutter the design leaves around one. Every region the
    design frames is framed — History, the commit detail, the Changes screen's
    three, the Conflicts screen's two and the Settings screen's two. Clone is not,
    because the design draws it as a centred 520px form on the bare background.
  - **A panel's title says whether it is a name or a path.** The design
    capitalises unconditionally and then hands a file path to it on three of its
    own screens — fine in a mockup of short names, wrong the moment a real one
    arrives, because `SRC/RENDER/LANE.RS` names no file and a path is the one
    label here a reader may need to retype.
  - **The commit detail opens at the right**, where the design puts it and at the
    width it gives it, with **Below** kept as a setting. Which reads better
    depends on the window, so it is offered rather than imposed.

- **CI on Linux, macOS and Windows**, running formatting, clippy and the whole
  suite. Cross-platform had been a claim since the first commit — the reason this
  exists is that GitKraken ran on all three, and jellygit had only ever been
  built on one.
  - The toolchain is not chosen in the workflow: `rust-toolchain.toml` pins it
    and rustup honours that file, so CI builds with what a contributor builds
    with and bumping it stays one edit in one place.

- `cargo run --release --example walk -- <repo>` times the cold read path.

### Known issues

- `tokens/graph.css` states the lane ramp was chosen for distance from the diff
  green and red, but lane 6 *is* the success green exactly (`#34D07E` dark,
  `#17A85F` light), and on dark lane 2 sits 24 units from `--diff-del-fg`. The
  port follows the design system as written; resolving it is a design decision.

- There is no self-updater. A built release has to be replaced by hand.

- **Nothing is notarised**, which needs a paid Apple Developer account. The
  macOS binaries are ad-hoc signed — that is what lets an Apple-silicon build
  run at all, and it is not the same thing. Gatekeeper only acts on a download
  that carries the quarantine attribute, which a browser attaches and `curl`
  does not; `xattr -d com.apple.quarantine jellygit` removes it. Windows
  SmartScreen warns about an unrecognised publisher.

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
[Unreleased]: https://github.com/trik/jellygit/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/trik/jellygit/releases/tag/v0.3.0
[0.2.0]: https://github.com/trik/jellygit/releases/tag/v0.2.0
[0.1.0]: https://github.com/trik/jellygit/releases/tag/v0.1.0

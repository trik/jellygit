//! The Changes screen: the working tree, staged and not, and the commit box.
//!
//! The screen owns only what the user has typed and clicked. It never touches a
//! repository: it reads a [`Status`] the worker fetched and returns an
//! [`Action`] describing what the user asked for, which the app turns into a
//! request. That keeps every git call on the worker thread and leaves the parts
//! worth testing — what may be committed, how a path is shown — as plain
//! functions.

use std::collections::BTreeSet;

use egui::{Align, Color32, Layout, RichText, Sense, pos2, vec2};
use jg_git::{Chosen, FileDiff, FileStatus, Patch, Status, StatusEntry};

use crate::diff;
use crate::icons::Icon;
use crate::style;
use crate::tokens::{Palette, radius, space, text};
use crate::widgets;

/// Which half of the working tree a file was picked from. The same path can be
/// in both, with different content in each, so a selection is not a path alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Staged,
    Unstaged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub side: Side,
    pub path: String,
}

/// What the user asked for. The app turns these into worker requests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Stage(Vec<String>),
    Unstage(Vec<String>),
    StageAll,
    UnstageAll,
    Discard(Vec<String>),
    Commit {
        summary: String,
        body: String,
        /// Replace the last commit rather than adding one.
        amend: bool,
    },
    /// The amend box was ticked or unticked. The app answers by filling the
    /// message in from `HEAD`, which is the only thing here that needs a
    /// repository.
    Amending(bool),
    /// Put the working tree aside.
    Stash,
    /// Move only part of a file between the two halves.
    Hunks {
        path: String,
        chosen: Vec<Chosen>,
        staged: bool,
    },
    Select(Selection),
    Refresh,
    /// The diff's Wrap toggle was clicked.
    Wrap,
}

/// `1 hunk`, `3 hunks`.
fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// Why the commit button is not available. Ordered by how much it matters:
/// a conflict has to be dealt with before anything else is worth saying.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocked {
    NoRepository,
    Conflicts,
    NothingToAmend,
    NothingStaged,
    NoSummary,
}

impl Blocked {
    fn message(self) -> &'static str {
        match self {
            Blocked::NoRepository => "No repository open.",
            Blocked::Conflicts => "Resolve the conflicts first.",
            Blocked::NothingToAmend => "There is no commit to amend yet.",
            Blocked::NothingStaged => "Stage something to commit.",
            Blocked::NoSummary => "A commit needs a summary.",
        }
    }
}

/// The length a summary is expected to stay inside, as git's own tooling
/// assumes when it formats a log.
pub const SUMMARY_BUDGET: usize = 72;

/// Whether a commit can be made, and if not, the first reason it cannot.
///
/// Amending needs nothing staged — rewording on its own is a normal thing to
/// want — but it does need a commit to amend, which an unborn branch has not
/// got. `committed` says whether there is one.
pub fn commit_blocked(
    status: Option<&Status>,
    summary: &str,
    amend: bool,
    committed: bool,
) -> Option<Blocked> {
    let Some(status) = status else {
        return Some(Blocked::NoRepository);
    };
    if status.has_conflicts() {
        return Some(Blocked::Conflicts);
    }
    if amend && !committed {
        return Some(Blocked::NothingToAmend);
    }
    if !amend && status.staged().next().is_none() {
        return Some(Blocked::NothingStaged);
    }
    if summary.trim().is_empty() {
        return Some(Blocked::NoSummary);
    }
    None
}

/// Split a path into the directory to mute and the file name to keep.
///
/// The name is what identifies a file in a list of thirty; the directory is
/// context. The design system asks for the two to be styled apart for exactly
/// that reason.
pub fn split_path(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(at) => path.split_at(at + 1),
        None => ("", path),
    }
}

/// The letter a file list puts in its status column, for one side of the entry.
pub fn letter(entry: &StatusEntry, side: Side) -> char {
    if entry.conflicted {
        return 'U';
    }
    let status = match side {
        Side::Staged => entry.index,
        Side::Unstaged => entry.worktree,
    };
    status.letter().unwrap_or('·')
}

/// Colour for a status letter, from the semantic ramp: this is the one place a
/// red genuinely means "gone" rather than "error".
pub fn status_color(p: &Palette, entry: &StatusEntry, side: Side) -> Color32 {
    if entry.conflicted {
        return p.danger;
    }
    let status = match side {
        Side::Staged => entry.index,
        Side::Unstaged => entry.worktree,
    };
    match status {
        FileStatus::Added | FileStatus::Untracked => p.success,
        FileStatus::Deleted => p.danger,
        FileStatus::Renamed | FileStatus::Copied => p.info,
        _ => p.warning,
    }
}

const ROW_H: f32 = 26.0;
const BOX_W: f32 = 13.0;
const STATUS_W: f32 = 12.0;
/// Width of the working-tree column, from the design system's commit screen:
/// where it starts, and where a double-click on its edge puts it back.
const PANEL_W: f32 = 340.0;
/// The narrowest the column can be dragged: a file name and its checkbox.
const PANEL_MIN_W: f32 = 220.0;
/// What the column leaves the diff beside it, however wide it is dragged.
const DIFF_MIN_W: f32 = 320.0;
/// Room for the message box below the file lists.
const COMMIT_H: f32 = 196.0;
/// What a panel costs before any content: its header band, the rule under it,
/// and the border top and bottom.
const PANEL_CHROME: f32 = widgets::HEADER_H + 3.0;
/// The gap the design system leaves between two panels.
const GAP: f32 = space::SP_4;

/// Divide the working-tree column between the file lists and the commit box.
///
/// The commit box has a fixed appetite — two text boxes, a counter and a button
/// row — but on a short window granting it would leave the file lists a strip.
/// So it takes what it asks for or half the column, whichever is less, and the
/// lists take what is left. The one thing that must always hold is that the two
/// of them fit: a panel sized past its room is not clipped, it is drawn over
/// whatever is beneath it.
fn column_split(height: f32) -> (f32, f32) {
    let commit = (COMMIT_H + PANEL_CHROME).min(height / 2.0);
    let lists = (height - commit - GAP).max(0.0);
    (lists, commit)
}

#[derive(Default)]
pub struct Changes {
    pub summary: String,
    pub body: String,
    pub selection: Option<Selection>,
    /// The selected file's changes, hunk by hunk, and what the screen stages
    /// from. Held rather than re-read so a choice acts on what was on screen.
    pub patch: Option<Patch>,
    /// The whole-file view, for a file with no hunks to choose between.
    pub diff: Option<FileDiff>,
    /// Whether the next commit replaces the last one rather than adding to it.
    pub amend: bool,
    /// Lines picked out of the patch, when the user is choosing more finely
    /// than a whole hunk. Cleared whenever the patch underneath it changes:
    /// line 4 of hunk 2 means nothing once the hunks have been recut.
    picked: diff::Picked,
    /// Paths waiting on a "really throw this away?" answer. Discarding is the
    /// one action here that destroys work no commit holds.
    pending_discard: Option<Vec<String>>,
    /// Files picked out together, to stage or discard at once: Ctrl+click adds
    /// or drops one, Shift+click takes a range. Always on one side — `marked_on`
    /// — because the same path in the other list is a different change.
    marked: BTreeSet<String>,
    marked_on: Option<Side>,
    /// Where a Shift+click range starts: the last file clicked without Shift.
    anchor: Option<String>,
    /// Whether the diff wraps long lines. The app's setting, handed in each
    /// frame rather than owned here: it is one choice for every diff.
    pub wrap: bool,
    /// The working-tree column's width, once its edge has been dragged.
    column_w: Option<f32>,
}

/// How many paths the discard dialog lists before saying how many more.
const LISTED: usize = 8;

impl Changes {
    /// Clear the message box, once a commit has actually been written.
    pub fn committed(&mut self) {
        self.summary.clear();
        self.body.clear();
        self.amend = false;
        self.selection = None;
        self.patch = None;
        self.diff = None;
        self.picked.clear();
        self.marked.clear();
        self.marked_on = None;
        self.anchor = None;
    }

    /// Take a freshly read patch, and forget which lines were picked out of the
    /// last one. Line 4 of hunk 2 means nothing once the hunks have been recut,
    /// and a selection that survives a restage would act on lines nobody chose.
    pub fn patched(&mut self, patch: Patch, whole: Option<FileDiff>) {
        self.patch = Some(patch);
        self.diff = whole;
        self.picked.clear();
    }

    /// Drop a selection that the working tree no longer has, so the diff pane
    /// does not keep showing a file that has been staged away or discarded.
    pub fn reconcile(&mut self, status: &Status) {
        let still_there = self.selection.as_ref().is_some_and(|s| match s.side {
            Side::Staged => status.staged().any(|e| e.path == s.path),
            Side::Unstaged => status.unstaged().any(|e| e.path == s.path),
        });
        if !still_there {
            self.selection = None;
            self.patch = None;
            self.diff = None;
            self.picked.clear();
        }

        // Picked files that were staged away or discarded are not picked any
        // more; neither is a range anchored on one of them.
        if let Some(side) = self.marked_on {
            let there: BTreeSet<&str> = match side {
                Side::Staged => status.staged().map(|e| e.path.as_str()).collect(),
                Side::Unstaged => status.unstaged().map(|e| e.path.as_str()).collect(),
            };
            self.marked.retain(|path| there.contains(path.as_str()));
            if self
                .anchor
                .as_deref()
                .is_some_and(|anchor| !there.contains(anchor))
            {
                self.anchor = None;
            }
        }
    }

    /// Whether `path` on `side` is one of the files picked out together.
    fn is_marked(&self, side: Side, path: &str) -> bool {
        self.marked_on == Some(side) && self.marked.contains(path)
    }

    /// A click on `path` in the `side` list, whose paths in order are `order`:
    /// on its own it picks that file alone, with `command` it adds or drops it,
    /// and with `shift` it picks everything from the last plain click to it.
    fn pick(&mut self, side: Side, order: &[&str], path: &str, shift: bool, command: bool) {
        if self.marked_on != Some(side) {
            self.marked.clear();
            self.anchor = None;
            self.marked_on = Some(side);
        }

        let from = self
            .anchor
            .as_deref()
            .and_then(|anchor| order.iter().position(|p| *p == anchor));
        let to = order.iter().position(|p| *p == path);
        match (shift, from, to) {
            (true, Some(from), Some(to)) => {
                if !command {
                    self.marked.clear();
                }
                let (lo, hi) = (from.min(to), from.max(to));
                self.marked
                    .extend(order[lo..=hi].iter().map(|p| (*p).to_owned()));
            }
            _ if command => {
                if !self.marked.remove(path) {
                    self.marked.insert(path.to_owned());
                }
                self.anchor = Some(path.to_owned());
            }
            _ => {
                self.marked = BTreeSet::from([path.to_owned()]);
                self.anchor = Some(path.to_owned());
            }
        }
    }

    /// Every picked file on `side`, in list order.
    fn targets_on(&self, side: Side, order: &[&str]) -> Vec<String> {
        if self.marked_on != Some(side) {
            return Vec::new();
        }
        order
            .iter()
            .filter(|p| self.marked.contains(**p))
            .map(|p| (*p).to_owned())
            .collect()
    }

    /// What a right-click on `path` acts on: every picked file, in list order,
    /// when it is one of them, and otherwise just itself.
    fn targets(&self, side: Side, order: &[&str], path: &str) -> Vec<String> {
        if self.is_marked(side, path) {
            self.targets_on(side, order)
        } else {
            vec![path.to_owned()]
        }
    }

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        status: Option<&Status>,
        committed: bool,
        busy: bool,
    ) -> Option<Action> {
        let Some(status) = status else {
            diff::spinner(ui, p, "reading the working tree…");
            return None;
        };

        let mut action = None;
        let height = ui.available_height();
        // Clamped every frame rather than when dragged, so a window made
        // narrower afterwards still leaves the diff its room.
        // The handle has item spacing on either side of it as well as its own
        // width.
        let between = GAP + 2.0 * ui.spacing().item_spacing.x;
        let widest = (ui.available_width() - between - DIFF_MIN_W).max(PANEL_MIN_W);
        let panel_w = self.column_w.unwrap_or(PANEL_W).clamp(PANEL_MIN_W, widest);

        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(panel_w, height), Layout::top_down(Align::Min), |ui| {
                ui.set_width(panel_w);
                let (list_h, commit_h) = column_split(height);

                ui.allocate_ui(vec2(panel_w, list_h), |ui| {
                    // The header's own actions land here rather than in
                    // `action`: a panel holds both closures at once, and both
                    // writing to the same place is two mutable borrows.
                    let mut from_header = None;
                    widgets::panel(
                        ui,
                        p,
                        widgets::Title::Label("Working tree"),
                        |ui| {
                            // The working tree changes under the app — an
                            // editor saves, a build writes — and nothing tells
                            // it so. A way to ask again is not a convenience
                            // here, it is the fallback.
                            if widgets::icon_button(ui, p, Icon::Refresh, false)
                                .on_hover_text("Read the working tree again")
                                .clicked()
                            {
                                from_header = Some(Action::Refresh);
                            }
                            // The design system's own header carries only the
                            // refresh, as an icon. Stash keeps its word:
                            // refresh is a glyph everybody reads, and "put all
                            // my work aside" is not something to leave to one.
                            if widgets::button(
                                ui,
                                p,
                                widgets::Variant::Ghost,
                                widgets::Size::Small,
                                Some(Icon::Stash),
                                "Stash",
                                !status.is_clean() && !busy,
                            )
                            .on_hover_text("Put the working tree aside for now")
                            .clicked()
                            {
                                from_header = Some(Action::Stash);
                            }
                        },
                        |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("worktree")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let staged: Vec<&StatusEntry> = status.staged().collect();
                                    let unstaged: Vec<&StatusEntry> = status.unstaged().collect();

                                    if let Some(a) =
                                        self.section(ui, p, Side::Staged, &staged, busy)
                                    {
                                        action = Some(a);
                                    }
                                    if let Some(a) =
                                        self.section(ui, p, Side::Unstaged, &unstaged, busy)
                                    {
                                        action = Some(a);
                                    }
                                });
                        },
                    );
                    // A click in the header beats one in the list below it:
                    // the list is where the pointer rests, the header is where
                    // it went on purpose.
                    action = from_header.or(action.take());
                });

                ui.add_space(GAP);
                ui.allocate_ui(vec2(panel_w, commit_h), |ui| {
                    widgets::panel(
                        ui,
                        p,
                        widgets::Title::Label("Commit"),
                        |_| {},
                        |ui| {
                            widgets::padded(ui, |ui| {
                                if let Some(a) = self.message_box(ui, p, status, committed, busy) {
                                    action = Some(a);
                                }
                            });
                        },
                    );
                });
            });

            // The gap between the column and the diff is the handle that
            // resizes it, as a side panel's edge is.
            let (gap, handle) = ui.allocate_exact_size(vec2(GAP, height), Sense::click_and_drag());
            let handle = handle.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
            // Following the pointer rather than adding up deltas, so the edge
            // stays under it after being dragged past either limit.
            if let Some(pos) = handle.interact_pointer_pos().filter(|_| handle.dragged()) {
                let w = panel_w + pos.x - gap.center().x;
                self.column_w = Some(w.clamp(PANEL_MIN_W, widest));
            }
            if handle.double_clicked() {
                self.column_w = None;
            }
            if handle.hovered() || handle.dragged() {
                ui.painter().vline(
                    gap.center().x,
                    gap.y_range(),
                    egui::Stroke::new(2.0, p.accent),
                );
            }

            // Given the column's full height rather than left to size itself:
            // a panel is a frame around its content, and an empty one would
            // otherwise be a short box floating in the middle of the screen.
            let rest = vec2(ui.available_width(), height);
            ui.allocate_ui(rest, |ui| {
                if let Some(a) = self.diff_pane(ui, p, busy) {
                    action = Some(a);
                }
            });
        });

        if let Some(a) = self.confirm_discard(ui, p) {
            action = Some(a);
        }

        action
    }

    /// One half of the working tree, with its own header and bulk action.
    fn section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        side: Side,
        entries: &[&StatusEntry],
        busy: bool,
    ) -> Option<Action> {
        let mut action = None;
        let order: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
        let (title, bulk, bulk_label) = match side {
            Side::Staged => ("STAGED", Action::UnstageAll, "Unstage all"),
            Side::Unstaged => ("UNSTAGED", Action::StageAll, "Stage all"),
        };

        let header = ui.available_rect_before_wrap();
        ui.painter().rect_filled(
            egui::Rect::from_min_size(header.min, vec2(header.width(), ROW_H)),
            0,
            p.bg_sunken,
        );
        ui.horizontal(|ui| {
            ui.add_space(space::SP_3);
            ui.label(
                RichText::new(format!("{title} · {}", entries.len()))
                    .font(style::semibold(text::FS_11))
                    .color(p.fg_muted),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(space::SP_3);
                if widgets::button(
                    ui,
                    p,
                    widgets::Variant::Ghost,
                    widgets::Size::Small,
                    None,
                    bulk_label,
                    !busy && !entries.is_empty(),
                )
                .clicked()
                {
                    action = Some(bulk);
                }
                // Only once there is more than one: a single file has its own
                // right-click, and a button that is always there is clutter.
                let picked = self.targets_on(side, &order);
                if side == Side::Unstaged
                    && picked.len() > 1
                    && widgets::button(
                        ui,
                        p,
                        widgets::Variant::Ghost,
                        widgets::Size::Small,
                        None,
                        &format!("Discard {}…", picked.len()),
                        !busy,
                    )
                    .on_hover_text("Discard the changes in the picked files")
                    .clicked()
                {
                    self.pending_discard = Some(picked);
                }
            });
        });

        if entries.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(space::SP_3);
                ui.label(
                    RichText::new("Nothing here.")
                        .font(style::ui(text::FS_12))
                        .color(p.fg_muted),
                );
            });
            ui.add_space(space::SP_2);
            return action;
        }

        for entry in entries {
            if let Some(a) = self.row(ui, p, entry, side, &order, busy) {
                action = Some(a);
            }
        }
        ui.add_space(space::SP_2);
        action
    }

    fn row(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        entry: &StatusEntry,
        side: Side,
        order: &[&str],
        busy: bool,
    ) -> Option<Action> {
        let mut action = None;
        let width = ui.available_width();
        let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
        let painter = ui.painter_at(rect);

        // The picked files are what is highlighted, once there are any on this
        // side: a file Ctrl+clicked out of them must stop looking picked even
        // though its diff is still the one on show.
        let selected = if self.marked_on == Some(side) && !self.marked.is_empty() {
            self.is_marked(side, &entry.path)
        } else {
            self.selection
                .as_ref()
                .is_some_and(|s| s.side == side && s.path == entry.path)
        };
        if selected {
            painter.rect_filled(rect, radius::XS, p.bg_selected);
        } else if response.hovered() {
            painter.rect_filled(rect, radius::XS, p.bg_hover);
        }

        // The checkbox is the staging control: ticked means staged, so ticking
        // one stages it and unticking one takes it back out.
        let box_rect = egui::Rect::from_center_size(
            pos2(rect.min.x + space::SP_4 + BOX_W / 2.0, rect.center().y),
            vec2(BOX_W, BOX_W),
        );
        let checked = side == Side::Staged;
        if checked {
            painter.rect_filled(box_rect, radius::XS, p.accent);
            let tick = [
                pos2(box_rect.min.x + 3.0, box_rect.center().y),
                pos2(box_rect.center().x - 0.5, box_rect.max.y - 4.0),
                pos2(box_rect.max.x - 3.0, box_rect.min.y + 4.0),
            ];
            painter.add(egui::Shape::line(
                tick.to_vec(),
                egui::Stroke::new(1.6, p.accent_fg),
            ));
        } else {
            painter.rect_stroke(
                box_rect,
                radius::XS,
                egui::Stroke::new(1.0, p.border_default),
                egui::StrokeKind::Inside,
            );
        }

        let mut x = box_rect.max.x + space::SP_3;
        painter.text(
            pos2(x + STATUS_W / 2.0, rect.center().y),
            egui::Align2::CENTER_CENTER,
            letter(entry, side),
            style::mono_bold(text::FS_12),
            status_color(p, entry, side),
        );
        x += STATUS_W + space::SP_3;

        // A submodule's `+1 −1` is the two `Subproject commit` lines of the
        // gitlink, and reading it as "one line changed" is worse than reading
        // nothing — what changed is which commit is pinned. The word goes in
        // that column instead, which is also the only place the row says it is
        // a submodule at all.
        let lines = match (entry.submodule, side) {
            (Some(_), _) => None,
            (None, Side::Staged) => entry.index_lines,
            (None, Side::Unstaged) => entry.worktree_lines,
        };
        let right = pos2(rect.max.x - space::SP_3, rect.center().y);
        let counted = match entry.submodule {
            Some(_) => {
                let galley = painter.layout_no_wrap(
                    "submodule".to_owned(),
                    style::ui(text::FS_11),
                    p.fg_muted,
                );
                let width = galley.size().x;
                painter.galley(
                    pos2(right.x - width, right.y - galley.size().y / 2.0),
                    galley,
                    p.fg_muted,
                );
                width
            }
            None => diff::counts(&painter, p, right, lines),
        };

        // Paths run off the left rather than the right when they are too long:
        // the file name is what identifies the row, and it lives at the end.
        let end = rect.max.x - space::SP_3 - counted;
        let font = style::mono(text::FS_12);
        let (dir, name) = split_path(&entry.path);
        let dir_galley = painter.layout_no_wrap(dir.to_owned(), font.clone(), p.fg_muted);
        let name_galley = painter.layout_no_wrap(name.to_owned(), font, p.fg_primary);
        let full = dir_galley.size().x + name_galley.size().x;
        let mut text_x = x;
        if full > end - x {
            text_x = end - full;
        }
        let y = rect.center().y - dir_galley.size().y / 2.0;
        let clip = painter.with_clip_rect(egui::Rect::from_min_max(
            pos2(x, rect.min.y),
            pos2(end, rect.max.y),
        ));
        clip.galley(pos2(text_x, y), dir_galley, p.fg_muted);
        clip.galley(
            pos2(text_x + full - name_galley.size().x, y),
            name_galley,
            p.fg_primary,
        );

        let hint = match (&entry.from, entry.submodule) {
            (Some(from), _) => format!("{}\nrenamed from {from}", entry.path),
            // Spelled out because the consequences differ and the row cannot
            // show them: committing records the pointer and nothing else, so
            // work left inside a submodule is work this commit will not carry —
            // and a pointer moved to a commit nobody has pushed is a repository
            // only this machine can check out.
            (None, Some(sub)) => {
                let mut hint = format!("{}\nsubmodule", entry.path);
                if sub.commit_changed {
                    hint.push_str("\nthe commit it is pinned at has moved");
                }
                if sub.modified {
                    hint.push_str(
                        "\nit has modified files inside it, which this commit will not record",
                    );
                }
                if sub.untracked {
                    hint.push_str("\nit has untracked files inside it");
                }
                hint
            }
            (None, None) => entry.path.clone(),
        };
        let response = response.on_hover_text(hint);

        if response.clicked() {
            let on_the_box = response
                .interact_pointer_pos()
                .is_some_and(|at| at.x <= box_rect.max.x + space::SP_2);

            action = Some(if on_the_box && !busy {
                let paths = vec![entry.path.clone()];
                match side {
                    Side::Staged => Action::Unstage(paths),
                    Side::Unstaged => Action::Stage(paths),
                }
            } else {
                let held = ui.input(|i| i.modifiers);
                self.pick(side, order, &entry.path, held.shift, held.command);
                let selection = Selection {
                    side,
                    path: entry.path.clone(),
                };
                // Another file's diff goes at once, so the pane says it is
                // reading rather than showing the last file under the new
                // one's name. Clicking the file already shown keeps it: there
                // is nothing to wait for that is not already on screen.
                if self.selection.as_ref() != Some(&selection) {
                    self.patch = None;
                    self.picked.clear();
                }
                self.selection = Some(selection.clone());
                self.diff = None;
                Action::Select(selection)
            });
        }

        let targets = self.targets(side, order, &entry.path);
        response.context_menu(|ui| {
            let n = targets.len();
            if n > 1 {
                let (verb, act): (&str, fn(Vec<String>) -> Action) = match side {
                    Side::Staged => ("Unstage", Action::Unstage),
                    Side::Unstaged => ("Stage", Action::Stage),
                };
                if ui
                    .add_enabled(!busy, egui::Button::new(format!("{verb} {n} files")))
                    .clicked()
                {
                    action = Some(act(targets.clone()));
                    ui.close();
                }
            }
            let label = if n > 1 {
                format!("Discard {n} files…")
            } else {
                "Discard changes…".to_owned()
            };
            if ui.button(label).clicked() {
                self.pending_discard = Some(targets.clone());
                ui.close();
            }
        });

        action
    }

    fn message_box(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        status: &Status,
        committed: bool,
        busy: bool,
    ) -> Option<Action> {
        let mut action = None;

        ui.add(
            egui::TextEdit::singleline(&mut self.summary)
                .desired_width(f32::INFINITY)
                .font(style::ui(text::FS_13))
                .hint_text("Summary"),
        );
        ui.add_space(space::SP_3);
        ui.add(
            egui::TextEdit::multiline(&mut self.body)
                .desired_width(f32::INFINITY)
                .desired_rows(3)
                .font(style::ui(text::FS_12))
                .hint_text("Describe what changed and why. Wrap at 72."),
        );
        ui.add_space(space::SP_3);

        let blocked = commit_blocked(Some(status), &self.summary, self.amend, committed);
        let staged = status.staged().count();

        ui.horizontal(|ui| {
            let over = self.summary.chars().count() > SUMMARY_BUDGET;
            ui.label(
                RichText::new(format!(
                    "{} / {SUMMARY_BUDGET}",
                    self.summary.chars().count()
                ))
                .font(style::mono(text::FS_11))
                .color(if over { p.warning } else { p.fg_muted }),
            );

            if ui
                .checkbox(
                    &mut self.amend,
                    RichText::new("Amend").font(style::ui(text::FS_11)),
                )
                .on_hover_text(
                    "Replace the last commit instead of adding one. \
                     Rewrites history: a commit already pushed will need a forced push.",
                )
                .changed()
            {
                action = Some(Action::Amending(self.amend));
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = match (self.amend, staged) {
                    (true, 0) => "Amend".to_owned(),
                    (true, 1) => "Amend with 1 file".to_owned(),
                    (true, n) => format!("Amend with {n} files"),
                    (false, 1) => "Commit 1 file".to_owned(),
                    (false, n) => format!("Commit {n} files"),
                };
                let button = widgets::button(
                    ui,
                    p,
                    widgets::Variant::Primary,
                    widgets::Size::Medium,
                    Some(Icon::Commit),
                    &label,
                    blocked.is_none() && !busy,
                );
                if button.clicked() {
                    action = Some(Action::Commit {
                        summary: self.summary.trim().to_owned(),
                        body: self.body.trim().to_owned(),
                        amend: self.amend,
                    });
                }
            });
        });

        // On its own line, not squeezed in beside the button: at this panel
        // width there is no room for a sentence next to a checkbox and a
        // button, and the three of them overlapped.
        if let Some(blocked) = blocked {
            ui.label(
                RichText::new(blocked.message())
                    .font(style::ui(text::FS_11))
                    .color(p.fg_muted),
            );
        }

        // The same shortcut the design system puts on the button.
        if blocked.is_none()
            && !busy
            && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter))
        {
            action = Some(Action::Commit {
                summary: self.summary.trim().to_owned(),
                body: self.body.trim().to_owned(),
                amend: self.amend,
            });
        }

        action
    }

    fn diff_pane(&mut self, ui: &mut egui::Ui, p: &Palette, busy: bool) -> Option<Action> {
        let Some(selection) = self.selection.clone() else {
            // Still a panel, so the screen keeps its shape while nothing is
            // picked. The design system titles this one `Diff` until a file
            // gives it a better name.
            return widgets::panel(
                ui,
                p,
                widgets::Title::Label("Diff"),
                |_| {},
                |ui| {
                    diff::note(ui, p, "Pick a file to see what changed.");
                    None
                },
            );
        };
        let staged = selection.side == Side::Staged;
        let mut action = None;
        let wrap = self.wrap;
        let mut wrapped = false;

        // Read before the panel, not inside its header closure: the body
        // closure borrows `self` mutably, and the two are held together.
        let hunks = self
            .patch
            .as_ref()
            .filter(|patch| !patch.hunks.is_empty())
            .map(|patch| plural(patch.hunks.len(), "hunk", "hunks"));

        widgets::panel(
            ui,
            p,
            widgets::Title::Path(&selection.path),
            |ui| {
                // What the header row used to say, now where the design system
                // puts a panel's own facts about itself.
                if let Some(hunks) = hunks {
                    ui.label(
                        RichText::new(hunks)
                            .font(style::mono(text::FS_11))
                            .color(p.fg_muted),
                    );
                }
                if diff::wrap_toggle(ui, p, wrap) {
                    wrapped = true;
                }
                ui.label(
                    RichText::new(if staged { "staged" } else { "not staged" })
                        .font(style::ui(text::FS_11))
                        .color(p.fg_muted),
                );
            },
            |ui| {
                match (&self.patch, &self.diff) {
                    (Some(patch), _) if !patch.hunks.is_empty() => {
                        let verb = if staged { "Unstage" } else { "Stage" };
                        let hunks = patch.hunks.len();
                        let chosen = match diff::patch_view(
                            ui,
                            p,
                            "worktree-patch",
                            patch,
                            verb,
                            &self.picked,
                            busy,
                            wrap,
                        ) {
                            // Every other hunk left alone: the point of the button
                            // is that it acts on the one it sits on.
                            Some(diff::Clicked::Hunk(n)) => {
                                let mut chosen = vec![Chosen::Nothing; hunks];
                                chosen[n] = Chosen::Whole;
                                Some(chosen)
                            }
                            Some(diff::Clicked::Selection) => Some(self.picked.chosen(hunks)),
                            Some(diff::Clicked::Line { hunk, line }) => {
                                self.picked.toggle(hunk, line);
                                None
                            }
                            None => None,
                        };
                        if let Some(chosen) = chosen {
                            action = Some(Action::Hunks {
                                path: selection.path.clone(),
                                chosen,
                                staged,
                            });
                        }
                    }
                    // No hunks to choose between: an untracked file, which is not
                    // in the index to be patched against, or a binary one.
                    (_, Some(d)) => diff::view(ui, p, "worktree-diff", d, wrap),
                    (Some(patch), None) if patch.binary => diff::note(ui, p, "Binary file."),
                    _ => diff::spinner(ui, p, "reading diff…"),
                }
            },
        );

        if wrapped {
            action = Some(Action::Wrap);
        }
        action
    }

    /// Ask before throwing work away. This is the only action on the screen
    /// that cannot be undone from inside git.
    fn confirm_discard(&mut self, ui: &mut egui::Ui, p: &Palette) -> Option<Action> {
        let paths = self.pending_discard.clone()?;
        let mut action = None;

        let modal = egui::Modal::new(egui::Id::new("confirm-discard")).show(ui.ctx(), |ui| {
            ui.set_width(360.0);
            ui.label(
                RichText::new(if paths.len() > 1 {
                    format!("Discard changes to {} files?", paths.len())
                } else {
                    "Discard changes?".to_owned()
                })
                .font(style::semibold(text::FS_15))
                .color(p.fg_primary),
            );
            ui.add_space(space::SP_3);
            for path in paths.iter().take(LISTED) {
                ui.label(
                    RichText::new(path)
                        .font(style::mono(text::FS_12))
                        .color(p.fg_secondary),
                );
            }
            if paths.len() > LISTED {
                ui.label(
                    RichText::new(format!("and {} more", paths.len() - LISTED))
                        .font(style::ui(text::FS_12))
                        .color(p.fg_muted),
                );
            }
            ui.add_space(space::SP_3);
            ui.label(
                RichText::new("This cannot be undone — the changes are in no commit.")
                    .font(style::ui(text::FS_12))
                    .color(p.fg_muted),
            );
            ui.add_space(space::SP_5);

            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::button(
                        ui,
                        p,
                        widgets::Variant::Danger,
                        widgets::Size::Medium,
                        None,
                        "Discard",
                        true,
                    )
                    .clicked()
                    {
                        action = Some(Action::Discard(paths.clone()));
                        self.pending_discard = None;
                    }
                    if widgets::button(
                        ui,
                        p,
                        widgets::Variant::Secondary,
                        widgets::Size::Medium,
                        None,
                        "Cancel",
                        true,
                    )
                    .clicked()
                    {
                        self.pending_discard = None;
                    }
                });
            });
        });

        if modal.should_close() {
            self.pending_discard = None;
        }

        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, index: FileStatus, worktree: FileStatus) -> StatusEntry {
        StatusEntry {
            path: path.into(),
            index,
            worktree,
            from: None,
            conflicted: false,
            index_lines: None,
            worktree_lines: None,
            submodule: None,
        }
    }

    fn status(entries: Vec<StatusEntry>) -> Status {
        Status { entries }
    }

    /// The bug this guards against is the one that has bitten twice already:
    /// content sized past the room it was given, drawn on top of its
    /// neighbour, with nothing failing.
    #[test]
    fn the_two_panels_never_ask_for_more_room_than_the_column_has() {
        for height in [0.0, 40.0, 120.0, 300.0, 700.0, 1600.0] {
            let (lists, commit) = column_split(height);

            assert!(lists >= 0.0 && commit >= 0.0, "negative at {height}");
            assert!(
                lists + commit <= height,
                "{lists} + {commit} overflows a column of {height}"
            );
        }
    }

    #[test]
    fn a_tall_column_gives_the_commit_box_all_it_asks_for() {
        let (_, commit) = column_split(900.0);

        assert_eq!(commit, COMMIT_H + PANEL_CHROME);
    }

    /// A window short enough that the commit box would fill it is still a
    /// window someone is staging files in.
    #[test]
    fn a_short_column_keeps_showing_files() {
        let (lists, commit) = column_split(240.0);

        assert!(lists > 0.0, "the file lists were squeezed out");
        assert!(
            commit < COMMIT_H + PANEL_CHROME,
            "the commit box took it all"
        );
    }

    #[test]
    fn a_path_splits_into_directory_and_name() {
        assert_eq!(split_path("src/render/lane.rs"), ("src/render/", "lane.rs"));
        assert_eq!(split_path("README.md"), ("", "README.md"));
        assert_eq!(split_path(""), ("", ""));
    }

    /// A path ending in a slash has no name to show. It must not panic or slice
    /// past the end.
    #[test]
    fn a_trailing_slash_leaves_an_empty_name() {
        assert_eq!(split_path("target/"), ("target/", ""));
    }

    #[test]
    fn committing_needs_something_staged_and_something_said() {
        let nothing = status(vec![]);
        let staged = status(vec![entry(
            "a.rs",
            FileStatus::Modified,
            FileStatus::Unmodified,
        )]);

        assert_eq!(
            commit_blocked(Some(&nothing), "a summary", false, true),
            Some(Blocked::NothingStaged)
        );
        assert_eq!(
            commit_blocked(Some(&staged), "   ", false, true),
            Some(Blocked::NoSummary)
        );
        assert_eq!(
            commit_blocked(Some(&staged), "a summary", false, true),
            None
        );
        assert_eq!(
            commit_blocked(None, "a summary", false, true),
            Some(Blocked::NoRepository)
        );
    }

    /// An unstaged edit is not something to commit, however much of it there is.
    #[test]
    fn amending_needs_nothing_staged() {
        // Rewording on its own is a normal thing to want, and refusing it here
        // would mean reaching for the terminal to do it.
        let nothing = status(vec![]);

        assert_eq!(
            commit_blocked(Some(&nothing), "a better summary", true, true),
            None
        );
        assert_eq!(
            commit_blocked(Some(&nothing), "a better summary", false, true),
            Some(Blocked::NothingStaged)
        );
    }

    #[test]
    fn amending_still_needs_a_commit_to_amend() {
        let staged = status(vec![entry(
            "a.rs",
            FileStatus::Modified,
            FileStatus::Unmodified,
        )]);

        assert_eq!(
            commit_blocked(Some(&staged), "a summary", true, false),
            Some(Blocked::NothingToAmend)
        );
    }

    #[test]
    fn amending_still_needs_a_summary() {
        let nothing = status(vec![]);

        assert_eq!(
            commit_blocked(Some(&nothing), "  ", true, true),
            Some(Blocked::NoSummary)
        );
    }

    /// A conflict outranks everything, amend included: git will not write a
    /// commit with unmerged paths whichever button was pressed.
    #[test]
    fn a_conflict_blocks_an_amend_too() {
        let mut conflicted = entry("a.rs", FileStatus::Modified, FileStatus::Modified);
        conflicted.conflicted = true;

        assert_eq!(
            commit_blocked(Some(&status(vec![conflicted])), "a summary", true, true),
            Some(Blocked::Conflicts)
        );
    }

    #[test]
    fn an_unstaged_change_does_not_unblock_the_button() {
        let loose = status(vec![entry(
            "a.rs",
            FileStatus::Unmodified,
            FileStatus::Modified,
        )]);

        assert_eq!(
            commit_blocked(Some(&loose), "a summary", false, true),
            Some(Blocked::NothingStaged)
        );
    }

    /// Conflicts come first: a half-merged file is the thing to deal with, and
    /// git will refuse the commit anyway.
    #[test]
    fn a_conflict_outranks_every_other_reason() {
        let mut conflicted = entry("a.rs", FileStatus::Modified, FileStatus::Modified);
        conflicted.conflicted = true;

        let status = status(vec![conflicted]);

        assert_eq!(
            commit_blocked(Some(&status), "", false, true),
            Some(Blocked::Conflicts)
        );
    }

    #[test]
    fn each_side_of_an_entry_shows_its_own_letter() {
        let e = entry("a.rs", FileStatus::Added, FileStatus::Modified);

        assert_eq!(letter(&e, Side::Staged), 'A');
        assert_eq!(letter(&e, Side::Unstaged), 'M');
    }

    #[test]
    fn an_untracked_file_reads_as_an_addition() {
        let e = entry("a.rs", FileStatus::Unmodified, FileStatus::Untracked);

        assert_eq!(letter(&e, Side::Unstaged), 'A');
    }

    #[test]
    fn a_conflict_reads_as_unmerged_on_both_sides() {
        let mut e = entry("a.rs", FileStatus::Modified, FileStatus::Modified);
        e.conflicted = true;

        assert_eq!(letter(&e, Side::Staged), 'U');
        assert_eq!(letter(&e, Side::Unstaged), 'U');
    }

    /// Staging a file empties it out of the unstaged list. A selection left
    /// pointing there would show a diff of a file that is no longer in that
    /// half.
    #[test]
    fn a_selection_that_moved_sides_is_dropped() {
        let mut changes = Changes {
            selection: Some(Selection {
                side: Side::Unstaged,
                path: "a.rs".into(),
            }),
            diff: Some(FileDiff::default()),
            ..Default::default()
        };

        changes.reconcile(&status(vec![entry(
            "a.rs",
            FileStatus::Modified,
            FileStatus::Unmodified,
        )]));

        assert_eq!(changes.selection, None);
        assert_eq!(changes.diff, None);
    }

    #[test]
    fn a_selection_that_is_still_there_survives() {
        let mut changes = Changes {
            selection: Some(Selection {
                side: Side::Staged,
                path: "a.rs".into(),
            }),
            ..Default::default()
        };

        changes.reconcile(&status(vec![entry(
            "a.rs",
            FileStatus::Modified,
            FileStatus::Unmodified,
        )]));

        assert!(changes.selection.is_some());
    }

    const ORDER: [&str; 4] = ["a", "b", "c", "d"];

    fn marked(changes: &Changes) -> Vec<&str> {
        changes.marked.iter().map(String::as_str).collect()
    }

    #[test]
    fn a_plain_click_picks_one_file_alone() {
        let mut changes = Changes::default();
        changes.pick(Side::Unstaged, &ORDER, "b", false, true);
        changes.pick(Side::Unstaged, &ORDER, "c", false, false);
        assert_eq!(marked(&changes), ["c"]);
    }

    #[test]
    fn ctrl_click_adds_and_drops() {
        let mut changes = Changes::default();
        changes.pick(Side::Unstaged, &ORDER, "a", false, false);
        changes.pick(Side::Unstaged, &ORDER, "c", false, true);
        assert_eq!(marked(&changes), ["a", "c"]);
        changes.pick(Side::Unstaged, &ORDER, "a", false, true);
        assert_eq!(marked(&changes), ["c"]);
    }

    #[test]
    fn shift_click_takes_the_range_either_way() {
        let mut changes = Changes::default();
        changes.pick(Side::Unstaged, &ORDER, "c", false, false);
        changes.pick(Side::Unstaged, &ORDER, "a", true, false);
        assert_eq!(marked(&changes), ["a", "b", "c"]);
        // The anchor stays where the plain click put it.
        changes.pick(Side::Unstaged, &ORDER, "d", true, false);
        assert_eq!(marked(&changes), ["c", "d"]);
    }

    /// The same path in the other list is a different change.
    #[test]
    fn picking_on_the_other_side_starts_again() {
        let mut changes = Changes::default();
        changes.pick(Side::Unstaged, &ORDER, "a", false, false);
        changes.pick(Side::Unstaged, &ORDER, "b", false, true);
        changes.pick(Side::Staged, &ORDER, "c", false, true);
        assert_eq!(marked(&changes), ["c"]);
        assert!(!changes.is_marked(Side::Unstaged, "a"));
    }

    #[test]
    fn a_right_click_acts_on_everything_picked_or_on_itself() {
        let mut changes = Changes::default();
        changes.pick(Side::Unstaged, &ORDER, "d", false, false);
        changes.pick(Side::Unstaged, &ORDER, "b", false, true);
        assert_eq!(changes.targets(Side::Unstaged, &ORDER, "d"), ["b", "d"]);
        assert_eq!(changes.targets(Side::Unstaged, &ORDER, "a"), ["a"]);
    }

    #[test]
    fn a_picked_file_that_went_away_is_dropped() {
        let mut changes = Changes::default();
        changes.pick(Side::Unstaged, &["a.rs", "b.rs"], "a.rs", false, false);
        changes.pick(Side::Unstaged, &["a.rs", "b.rs"], "b.rs", false, true);

        changes.reconcile(&status(vec![entry(
            "b.rs",
            FileStatus::Unmodified,
            FileStatus::Modified,
        )]));

        assert_eq!(marked(&changes), ["b.rs"]);
    }

    /// Every piece of text the Changes screen paints in one frame.
    fn painted(ctx: &egui::Context, changes: &mut Changes, status: &Status, wrap: bool) -> String {
        let p = Palette::new(crate::tokens::Theme::Dark);
        changes.wrap = wrap;

        let mut said = String::new();
        // Twice: a scroll area learns its size on the first frame.
        for _ in 0..2 {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1200.0, 700.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        changes.ui(ui, &p, Some(status), true, false);
                    });
                },
            );
            out.textures_delta.clear();
            said.clear();
            for clipped in &out.shapes {
                if let egui::epaint::Shape::Text(t) = &clipped.shape {
                    said.push_str(t.galley.text());
                    said.push('\n');
                }
            }
        }
        said
    }

    fn patch_of(path: &str, new: &str) -> Patch {
        Patch::parse(&format!(
            "diff --git a/{path} b/{path}\nindex 1..2 100644\n--- a/{path}\n+++ b/{path}\n\
             @@ -1 +1 @@\n-old\n+{new}\n"
        ))
    }

    /// Picking another file must show its diff, whichever way lines are laid.
    #[test]
    fn the_diff_shown_is_the_selected_files() {
        let status = status(vec![
            entry("a.txt", FileStatus::Unmodified, FileStatus::Modified),
            entry("b.txt", FileStatus::Unmodified, FileStatus::Modified),
        ]);
        // One context throughout, as the app has: whatever egui remembers
        // between frames is part of what is being tested.
        let ctx = egui::Context::default();
        ctx.set_fonts(style::fonts());
        style::apply(&ctx, &Palette::new(crate::tokens::Theme::Dark));
        for wrap in [false, true] {
            let mut changes = Changes {
                selection: Some(Selection {
                    side: Side::Unstaged,
                    path: "a.txt".into(),
                }),
                ..Default::default()
            };
            changes.patched(patch_of("a.txt", "from a"), None);
            assert!(painted(&ctx, &mut changes, &status, wrap).contains("from a"));

            changes.selection = Some(Selection {
                side: Side::Unstaged,
                path: "b.txt".into(),
            });
            changes.patched(patch_of("b.txt", "from b"), None);
            let said = painted(&ctx, &mut changes, &status, wrap);
            assert!(said.contains("from b"), "wrap {wrap}: {said}");
            assert!(!said.contains("from a"), "wrap {wrap}: {said}");
        }
    }

    /// A click on a file in the list picks it, with a diff already on show.
    #[test]
    fn clicking_another_file_selects_it() {
        let status = status(vec![
            entry("a.txt", FileStatus::Unmodified, FileStatus::Modified),
            entry("b.txt", FileStatus::Unmodified, FileStatus::Modified),
        ]);
        let ctx = egui::Context::default();
        ctx.set_fonts(style::fonts());
        let p = Palette::new(crate::tokens::Theme::Dark);
        style::apply(&ctx, &p);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 700.0));

        for wrap in [false, true] {
            let mut changes = Changes {
                selection: Some(Selection {
                    side: Side::Unstaged,
                    path: "a.txt".into(),
                }),
                wrap,
                ..Default::default()
            };
            changes.patched(patch_of("a.txt", "from a"), None);

            let frame = |events: Vec<egui::Event>, changes: &mut Changes| {
                let mut action = None;
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            action = changes.ui(ui, &p, Some(&status), true, false);
                        });
                    },
                );
                out.textures_delta.clear();
                (action, out.shapes)
            };

            frame(Vec::new(), &mut changes);
            let (_, shapes) = frame(Vec::new(), &mut changes);
            let at = shapes
                .iter()
                .find_map(|c| match &c.shape {
                    egui::epaint::Shape::Text(t) if t.galley.text() == "b.txt" => {
                        Some(t.pos + t.galley.rect.center().to_vec2())
                    }
                    _ => None,
                })
                .expect("b.txt is drawn");

            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(vec![egui::Event::PointerMoved(at)], &mut changes);
            frame(vec![button(true)], &mut changes);
            let (action, _) = frame(vec![button(false)], &mut changes);

            assert_eq!(
                action,
                Some(Action::Select(Selection {
                    side: Side::Unstaged,
                    path: "b.txt".into(),
                })),
                "wrap {wrap}"
            );
            // Until b's diff arrives the pane is reading, not showing a's.
            assert!(changes.patch.is_none(), "wrap {wrap}");
            let (_, shapes) = frame(Vec::new(), &mut changes);
            let said: String = shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::epaint::Shape::Text(t) => Some(t.galley.text().to_owned()),
                    _ => None,
                })
                .collect();
            assert!(!said.contains("from a"), "wrap {wrap}: {said}");
            assert!(said.contains("reading diff"), "wrap {wrap}: {said}");
        }
    }

    #[test]
    fn committing_clears_the_message() {
        let mut changes = Changes {
            summary: "a summary".into(),
            body: "a body".into(),
            ..Default::default()
        };

        changes.committed();

        assert!(changes.summary.is_empty());
        assert!(changes.body.is_empty());
    }
}

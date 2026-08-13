//! The application: sidebar, commit graph, commit detail.

use std::collections::HashMap;
use std::path::PathBuf;

use egui::{Align, Color32, Layout, RichText, Sense, pos2, vec2};
use jg_git::{ChangeKind, DiffLine, FileChange, FileDiff, ObjectId, RefKind};

use crate::graph::{self, Metrics, Node};
use crate::style;
use crate::tokens::{Palette, Theme, chrome, radius, space, text};
use crate::worker::{Loaded, Reply, Request, Worker};

/// What the detail pane is showing for the selected commit.
#[derive(Default)]
struct Detail {
    commit: Option<ObjectId>,
    changes: Option<Vec<FileChange>>,
    /// Selected path, and its diff once it arrives.
    file: Option<String>,
    diff: Option<FileDiff>,
}

pub struct App {
    worker: Worker,
    repo: Option<Loaded>,
    error: Option<String>,
    /// Set between asking to open a repository and the reply arriving.
    opening: bool,

    selected: Option<usize>,
    detail: Detail,
    metrics: Metrics,
    /// Diffs already fetched for the selected commit, so that clicking back and
    /// forth between files does not go to disk again.
    diff_cache: HashMap<String, FileDiff>,

    theme: Theme,
    palette: Palette,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> Self {
        let theme = Theme::default();
        let palette = Palette::new(theme);

        cc.egui_ctx.set_fonts(style::fonts());
        style::apply(&cc.egui_ctx, &palette);

        let ctx = cc.egui_ctx.clone();
        let worker = Worker::spawn(move || ctx.request_repaint());

        let opening = open.is_some();
        if let Some(path) = open {
            worker.send(Request::Open(path));
        }

        Self {
            worker,
            repo: None,
            error: None,
            opening,
            selected: None,
            detail: Detail::default(),
            metrics: Metrics::default(),
            diff_cache: HashMap::new(),
            theme,
            palette,
        }
    }

    fn set_theme(&mut self, ctx: &egui::Context, theme: Theme) {
        self.theme = theme;
        self.palette = Palette::new(theme);
        style::apply(ctx, &self.palette);
    }

    fn open(&mut self, path: PathBuf) {
        self.opening = true;
        self.error = None;
        self.worker.send(Request::Open(path));
    }

    fn take_replies(&mut self) {
        // Collected first: `drain` borrows the worker, and handling a reply
        // needs `&mut self`.
        let replies: Vec<Reply> = self.worker.drain().collect();

        for reply in replies {
            match reply {
                Reply::Opened(loaded) => {
                    self.opening = false;
                    self.error = None;
                    self.repo = Some(*loaded);
                    self.selected = None;
                    self.detail = Detail::default();
                    self.diff_cache.clear();
                }
                Reply::Changes(id, changes) => {
                    if self.detail.commit == Some(id) {
                        // Show the first file straight away: opening a commit
                        // to then have to click again is a wasted step.
                        if let Some(first) = changes.first() {
                            let path = first.path.clone();
                            self.detail.file = Some(path.clone());
                            self.worker.send(Request::Diff(id, path));
                        }
                        self.detail.changes = Some(changes);
                    }
                }
                Reply::Diff(id, path, diff) => {
                    if self.detail.commit == Some(id) {
                        self.diff_cache.insert(path.clone(), diff.clone());
                        if self.detail.file.as_deref() == Some(path.as_str()) {
                            self.detail.diff = Some(diff);
                        }
                    }
                }
                Reply::Failed(message) => {
                    self.opening = false;
                    self.error = Some(message);
                }
            }
        }
    }

    fn select(&mut self, row: usize) {
        let Some(repo) = &self.repo else { return };
        let Some(commit) = repo.commits.get(row) else {
            return;
        };

        if self.selected == Some(row) {
            return;
        }
        self.selected = Some(row);
        self.detail = Detail {
            commit: Some(commit.id),
            ..Default::default()
        };
        self.diff_cache.clear();
        self.worker.send(Request::Changes(commit.id));
    }

    fn select_file(&mut self, path: String) {
        let Some(id) = self.detail.commit else { return };

        self.detail.diff = self.diff_cache.get(&path).cloned();
        if self.detail.diff.is_none() {
            self.worker.send(Request::Diff(id, path.clone()));
        }
        self.detail.file = Some(path);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.take_replies();

        let p = self.palette;
        let ctx = ui.ctx().clone();

        egui::Panel::top("toolbar")
            .exact_size(chrome::TOOLBAR_H)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.add_space(space::SP_5);
                    if ui.button("Open repository…").clicked()
                        && let Some(path) = rfd::FileDialog::new().pick_folder()
                    {
                        self.open(path);
                    }

                    if let Some(repo) = &self.repo {
                        ui.add_space(space::SP_5);
                        ui.label(
                            RichText::new(repo.path.display().to_string())
                                .font(style::medium(text::FS_13))
                                .color(p.fg_primary),
                        );
                        match &repo.head.branch {
                            Some(branch) => ui.label(
                                RichText::new(branch)
                                    .font(style::mono(text::FS_12))
                                    .color(p.accent),
                            ),
                            None => ui.label(
                                RichText::new("detached HEAD")
                                    .font(style::mono(text::FS_12))
                                    .color(p.warning),
                            ),
                        };
                        ui.label(
                            RichText::new(format!("{} commits", repo.commits.len()))
                                .font(style::ui(text::FS_12))
                                .color(p.fg_muted),
                        );
                    }

                    if self.opening {
                        ui.add_space(space::SP_5);
                        ui.spinner();
                        ui.label(
                            RichText::new("reading history…")
                                .font(style::ui(text::FS_12))
                                .color(p.fg_secondary),
                        );
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(space::SP_5);
                        if ui
                            .button(
                                RichText::new(self.theme.toggled().label())
                                    .font(style::ui(text::FS_12)),
                            )
                            .on_hover_text("Switch theme")
                            .clicked()
                        {
                            self.set_theme(&ctx, self.theme.toggled());
                        }
                    });
                });
            });

        if let Some(error) = self.error.clone() {
            egui::Panel::top("error").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(error).color(p.danger));
                    if ui.small_button("dismiss").clicked() {
                        self.error = None;
                    }
                });
            });
        }

        egui::Panel::left("refs")
            .default_size(200.0)
            .show(ui, |ui| {
                self.refs_sidebar(ui);
            });

        if self.selected.is_some() {
            egui::Panel::bottom("detail")
                .resizable(true)
                .default_size(280.0)
                .show(ui, |ui| {
                    self.detail_pane(ui);
                });
        }

        egui::CentralPanel::default().show(ui, |ui| {
            self.graph_view(ui);
        });
    }
}

impl App {
    fn refs_sidebar(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let Some(repo) = &self.repo else {
            ui.add_space(space::SP_4);
            ui.label(
                RichText::new("No repository open.")
                    .font(style::ui(text::FS_12))
                    .color(p.fg_muted),
            );
            return;
        };

        // Cloned so that the click handler below can borrow `self` mutably.
        let refs = repo.refs.clone();
        let head = repo.head.branch.clone();
        let rows: HashMap<ObjectId, usize> = repo
            .commits
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id, i))
            .collect();

        egui::ScrollArea::vertical().show(ui, |ui| {
            // Branch names get long. Truncating keeps one branch to one row, so
            // the list stays scannable instead of reflowing as names wrap.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);

            for (kind, title) in [
                (RefKind::LocalBranch, "Branches"),
                (RefKind::RemoteBranch, "Remotes"),
                (RefKind::Tag, "Tags"),
            ] {
                let group: Vec<_> = refs.iter().filter(|r| r.kind == kind).collect();
                if group.is_empty() {
                    continue;
                }

                ui.add_space(space::SP_5);
                ui.label(
                    RichText::new(title.to_uppercase())
                        .font(style::medium(text::FS_11))
                        .color(p.fg_muted),
                );
                ui.add_space(space::SP_1);

                for entry in group {
                    let is_head =
                        kind == RefKind::LocalBranch && head.as_deref() == Some(&entry.name);
                    let color = ref_color(&p, kind, is_head);

                    // Mono, and the exact name git prints — a ref is an
                    // identifier the user will retype, not prose.
                    let label = RichText::new(&entry.name)
                        .font(if is_head {
                            style::mono_bold(text::FS_12)
                        } else {
                            style::mono(text::FS_12)
                        })
                        .color(color);

                    if ui.selectable_label(is_head, label).clicked()
                        && let Some(&row) = rows.get(&entry.target)
                    {
                        self.select(row);
                    }
                }
            }
        });
    }

    fn graph_view(&mut self, ui: &mut egui::Ui) {
        let Some(repo) = &self.repo else {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new("Open a repository to see its history.").weak());
            });
            return;
        };
        if repo.commits.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new("Nothing committed yet.").weak());
            });
            return;
        }

        let p = self.palette;
        let m = self.metrics;
        let rows = repo.commits.len();
        let gutter = m.width(repo.layout.lane_count);
        let background = p.bg_surface;
        let mut clicked = None;

        // Only the visible rows are laid out and painted. This is what keeps a
        // hundred-thousand-commit history scrolling at frame rate: the cost of
        // a frame is set by the height of the window, not the size of the repo.
        egui::ScrollArea::vertical()
            .auto_shrink([false; 2])
            .show_rows(ui, m.row_height, rows, |ui, range| {
                let full = ui.available_width();
                let (response, painter) = ui.allocate_painter(
                    vec2(full, m.row_height * range.len() as f32),
                    Sense::click(),
                );
                let top = response.rect.min;

                // Content space puts row 0 at the top of the whole list; the
                // painter starts at the first visible row, so shift by it.
                let origin = top.to_vec2() - vec2(0.0, m.row_y(range.start) - m.row_height / 2.0);

                let hover = response.hover_pos().map(|p| {
                    let local = p.y - top.y;
                    range.start + (local / m.row_height).floor().max(0.0) as usize
                });

                // A row's diagonals reach into the row above, so paint one row
                // beyond the window at each end to avoid lines being clipped
                // mid-curve at the edge of the view.
                let from = range.start.saturating_sub(1);
                let to = (range.end + 1).min(rows);

                let mut segments = Vec::new();
                for i in from..to {
                    if let Some(row) = repo.layout.rows.get(i) {
                        graph::segments(i, row, &m, &mut segments);
                    }
                }
                // Hovering a row fades every branch line but the one it sits
                // on, so a single history can be followed down the page.
                let focus = hover
                    .and_then(|i| repo.layout.rows.get(i))
                    .map(|row| row.color);
                graph::paint(&painter, &segments, origin, &p, focus, &m);

                // Fixed column edges, so the eye can scan straight down them
                // rather than following a ragged right edge.
                // Right to left: age, author, hash, and the summary takes what
                // is left. Each boundary is derived from the one to its right so
                // the columns cannot drift into each other.
                let right = top.x + full;
                let age_right = right - space::SP_5;
                let age_left = age_right - AGE_W;
                let author_left = age_left - AUTHOR_W;
                let hash_left = author_left - HASH_W;
                let summary_end = hash_left - space::SP_5;

                let now = now();

                for i in range.clone() {
                    let Some(row) = repo.layout.rows.get(i) else {
                        continue;
                    };
                    let Some(commit) = repo.commits.get(i) else {
                        continue;
                    };
                    let y = m.row_y(i) + origin.y;
                    let selected = self.selected == Some(i);
                    let rect = egui::Rect::from_min_size(
                        pos2(top.x, y - m.row_height / 2.0),
                        vec2(full, m.row_height),
                    );

                    // Selection is a jelly fill plus a rule inside the left
                    // edge — never a border around the row, which would fight
                    // the graph lines running through it.
                    if selected {
                        painter.rect_filled(rect, radius::XS, p.bg_selected);
                        painter.rect_filled(
                            egui::Rect::from_min_size(rect.min, vec2(2.0, rect.height())),
                            0,
                            p.accent,
                        );
                    } else if hover == Some(i) {
                        painter.rect_filled(rect, radius::XS, p.bg_hover);
                    }

                    let color = p.lanes.get(row.color);
                    let is_head = repo.head.target == Some(commit.id);
                    graph::paint_dot(
                        &painter,
                        pos2(m.lane_x(row.lane) + origin.x, y),
                        color,
                        background,
                        Node::of(is_head, commit.parents.len()),
                        &m,
                    );

                    let mut x = top.x + gutter;
                    for entry in repo.refs_by_row.get(&i).into_iter().flatten() {
                        let is_head_ref = entry.kind == RefKind::LocalBranch
                            && repo.head.branch.as_deref() == Some(&entry.name);
                        x = badge(
                            &painter,
                            pos2(x, y),
                            &entry.name,
                            ref_color(&p, entry.kind, is_head_ref),
                            ui,
                        );
                    }

                    painter
                        .with_clip_rect(egui::Rect::from_min_max(
                            pos2(x, rect.min.y),
                            pos2(summary_end, rect.max.y),
                        ))
                        .text(
                            pos2(x + space::SP_2, y),
                            egui::Align2::LEFT_CENTER,
                            &commit.summary,
                            style::ui(text::FS_13),
                            p.fg_primary,
                        );

                    painter.text(
                        pos2(hash_left, y),
                        egui::Align2::LEFT_CENTER,
                        short_hash(&commit.id),
                        style::mono(text::FS_11),
                        p.fg_muted,
                    );

                    // Clipped to its own column: author names are long and a
                    // spill would run straight into the age.
                    painter
                        .with_clip_rect(egui::Rect::from_min_max(
                            pos2(author_left, rect.min.y),
                            pos2(age_left - space::SP_4, rect.max.y),
                        ))
                        .text(
                            pos2(author_left, y),
                            egui::Align2::LEFT_CENTER,
                            &commit.author_name,
                            style::ui(text::FS_12),
                            p.fg_secondary,
                        );

                    painter.text(
                        pos2(age_right, y),
                        egui::Align2::RIGHT_CENTER,
                        format_age(commit.time, now),
                        style::mono(text::FS_11),
                        p.fg_muted,
                    );
                }

                if response.clicked()
                    && let Some(row) = hover
                    && row < rows
                {
                    clicked = Some(row);
                }
            });

        if let Some(row) = clicked {
            self.select(row);
        }
    }

    fn detail_pane(&mut self, ui: &mut egui::Ui) {
        let Some(repo) = &self.repo else { return };
        let Some(commit) = self.selected.and_then(|i| repo.commits.get(i)).cloned() else {
            return;
        };

        let p = self.palette;

        ui.add_space(space::SP_4);
        ui.label(
            RichText::new(&commit.summary)
                .font(style::semibold(text::FS_15))
                .color(p.fg_primary),
        );
        ui.add_space(space::SP_1);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(short_hash(&commit.id))
                    .font(style::mono(text::FS_12))
                    .color(p.accent),
            );
            ui.label(
                RichText::new(format!("{} <{}>", commit.author_name, commit.author_email))
                    .font(style::ui(text::FS_12))
                    .color(p.fg_secondary),
            );
            ui.label(
                RichText::new(format_date(commit.time))
                    .font(style::mono(text::FS_11))
                    .color(p.fg_muted),
            );
        });
        if !commit.body.is_empty() {
            ui.add_space(space::SP_3);
            // Capped and scrolled: a long message would otherwise push the diff
            // down to a couple of visible lines, and the diff is what the pane
            // is for.
            egui::ScrollArea::vertical()
                .id_salt("body")
                .max_height(90.0)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(&commit.body)
                            .font(style::ui(text::FS_12))
                            .color(p.fg_secondary),
                    );
                });
        }

        ui.add_space(space::SP_4);
        ui.separator();

        let Some(changes) = self.detail.changes.clone() else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new("reading changes…")
                        .font(style::ui(text::FS_12))
                        .color(p.fg_muted),
                );
            });
            return;
        };
        if changes.is_empty() {
            ui.label(
                RichText::new("No file changes.")
                    .font(style::ui(text::FS_12))
                    .color(p.fg_muted),
            );
            return;
        }

        let mut pick = None;
        ui.horizontal_top(|ui| {
            egui::ScrollArea::vertical()
                .id_salt("files")
                .max_width(280.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_min_width(260.0);
                    // The enclosing `horizontal_top` would otherwise make the
                    // file rows flow sideways off the edge of the pane.
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        // Paths are long and the pane is narrow; truncating
                        // keeps one file to one row.
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);

                        for change in &changes {
                            let (mark, color) = match &change.kind {
                                ChangeKind::Added => ("+", p.success),
                                ChangeKind::Deleted => ("-", p.danger),
                                ChangeKind::Modified => ("~", p.info),
                                ChangeKind::Renamed { .. } => (">", p.warning),
                            };
                            let selected = self.detail.file.as_deref() == Some(&change.path);

                            let label = ui.selectable_label(
                                selected,
                                RichText::new(format!("{mark} {}", change.path))
                                    .font(style::mono(text::FS_11))
                                    .color(color),
                            );
                            let label = match &change.kind {
                                ChangeKind::Renamed { from } => {
                                    label.on_hover_text(format!("renamed from {from}"))
                                }
                                _ => label.on_hover_text(&change.path),
                            };
                            if label.clicked() {
                                pick = Some(change.path.clone());
                            }
                        }
                    });
                });

            ui.separator();
            self.diff_view(ui);
        });

        if let Some(path) = pick {
            self.select_file(path);
        }
    }

    fn diff_view(&self, ui: &mut egui::Ui) {
        let p = self.palette;
        let note = |ui: &mut egui::Ui, message: &str| {
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.label(
                    RichText::new(message)
                        .font(style::ui(text::FS_12))
                        .color(p.fg_muted),
                );
            });
        };

        let Some(diff) = &self.detail.diff else {
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("reading diff…")
                            .font(style::ui(text::FS_12))
                            .color(p.fg_muted),
                    );
                });
            });
            return;
        };

        if diff.binary {
            note(ui, "Binary file.");
            return;
        }
        if diff.lines.is_empty() {
            note(ui, "No textual changes.");
            return;
        }

        let font = style::mono(text::FS_12);
        let row_h = (text::FS_12 * text::LH_CODE).ceil();

        egui::ScrollArea::both()
            .id_salt("diff")
            .auto_shrink([false, false])
            .show_rows(ui, row_h, diff.lines.len(), |ui, range| {
                let width = ui.available_width().max(320.0);
                let (_, painter) =
                    ui.allocate_painter(vec2(width, row_h * range.len() as f32), Sense::hover());
                let top = painter.clip_rect().min;

                for (n, line) in diff.lines[range].iter().enumerate() {
                    let y = top.y + row_h * n as f32;
                    let rect = egui::Rect::from_min_size(pos2(top.x, y), vec2(width, row_h));

                    // A jelly fill plus a saturated stripe in the gutter, so a
                    // change is legible on the light theme where a tinted
                    // background alone nearly disappears.
                    let (fill, stripe, fg) = match line {
                        DiffLine::Added { .. } => {
                            (Some(p.diff_add_bg), Some(p.diff_add_gutter), p.diff_add_fg)
                        }
                        DiffLine::Removed { .. } => {
                            (Some(p.diff_del_bg), Some(p.diff_del_gutter), p.diff_del_fg)
                        }
                        DiffLine::Hunk(_) => (Some(p.bg_sunken), None, p.fg_muted),
                        DiffLine::Context { .. } => (None, None, p.diff_ctx_fg),
                    };
                    if let Some(fill) = fill {
                        painter.rect_filled(rect, 0, fill);
                    }
                    if let Some(stripe) = stripe {
                        painter.rect_filled(
                            egui::Rect::from_min_size(
                                pos2(top.x + GUTTER_W, y),
                                vec2(STRIPE_W, row_h),
                            ),
                            0,
                            stripe,
                        );
                    }

                    // Two line-number columns, old then new, ahead of the stripe.
                    let number = |value: Option<u32>, x: f32| {
                        if let Some(value) = value {
                            painter.text(
                                pos2(top.x + x, y + row_h / 2.0),
                                egui::Align2::RIGHT_CENTER,
                                value,
                                font.clone(),
                                p.fg_muted,
                            );
                        }
                    };
                    number(line.old_line(), NUMBER_W);
                    number(line.new_line(), GUTTER_W - space::SP_2);

                    let sign = match line {
                        DiffLine::Added { .. } => "+",
                        DiffLine::Removed { .. } => "-",
                        _ => " ",
                    };
                    painter.text(
                        pos2(top.x + GUTTER_W + STRIPE_W + space::SP_3, y + row_h / 2.0),
                        egui::Align2::LEFT_CENTER,
                        format!("{sign} {}", line.text()),
                        font.clone(),
                        fg,
                    );
                }
            });
    }
}

/// Fixed widths for the right-hand columns of the commit list. The design
/// system asks for fixed columns so the eye can scan down them; a ragged edge
/// is what makes a dense list tiring to read.
const HASH_W: f32 = 62.0;
const AUTHOR_W: f32 = 150.0;
const AGE_W: f32 = 44.0;

/// Diff gutter: an old and a new line-number column, then the stripe that
/// marks the change.
const NUMBER_W: f32 = 38.0;
const GUTTER_W: f32 = NUMBER_W * 2.0;
const STRIPE_W: f32 = 3.0;

/// Abbreviated object id, at git's default length.
fn short_hash(id: &ObjectId) -> String {
    id.to_string()[..7].to_owned()
}

/// Colour for a ref, taken from the lane ramp rather than the semantic one.
///
/// The design system is explicit about this: a red semantic colour on a branch
/// name would make an ordinary ref read as an error. Each kind gets a fixed
/// lane hue so the three stay tellable apart at a glance.
fn ref_color(p: &Palette, kind: RefKind, is_head: bool) -> Color32 {
    match kind {
        // The checked-out branch takes the brand hue; other locals are dimmed
        // from it so the current one stands out in a long list.
        RefKind::LocalBranch if is_head => p.lanes.get(0),
        RefKind::LocalBranch => p.lanes.get(0).gamma_multiply(0.75),
        RefKind::RemoteBranch => p.lanes.get(4),
        RefKind::Tag => p.lanes.get(7),
    }
}

/// Draw a ref badge and return the x coordinate the next one should start at.
fn badge(
    painter: &egui::Painter,
    at: egui::Pos2,
    text: &str,
    color: Color32,
    ui: &egui::Ui,
) -> f32 {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let galley = painter.layout_no_wrap(text.to_owned(), font, color);
    let size = galley.size() + vec2(10.0, 3.0);
    let rect = egui::Rect::from_center_size(at + vec2(size.x / 2.0, 0.0), size);

    painter.rect_filled(rect, 3.0, color.gamma_multiply(0.18));
    painter.galley(rect.center() - galley.size() / 2.0, galley, color);

    rect.max.x + 4.0
}

/// `YYYY-MM-DD HH:MM`, in UTC.
///
/// Written out rather than pulled in from a date library: this is the only
/// formatting the app does, and the civil-from-days conversion is small enough
/// to be worth a dependency less.
fn format_date(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let time = seconds.rem_euclid(86_400);

    // Howard Hinnant's civil_from_days, with the era shifted to start in March
    // so that a leap day lands at the end of a year rather than the middle.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);

    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        time / 3600,
        (time % 3600) / 60
    )
}

/// Age of a commit, in the compact form the commit list uses: `2h`, `3d`, `5mo`.
///
/// The list shows this instead of a timestamp because the useful question while
/// scanning history is "how long ago", not "on what date" — the detail pane has
/// the exact time for when that is the question.
fn format_age(seconds: i64, now: i64) -> String {
    let age = now.saturating_sub(seconds);
    if age < 0 {
        // Clock skew, or a commit dated in the future. Better to admit it than
        // to render a negative age.
        return "—".into();
    }

    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    // Averaged, because the column only needs to be right to a unit.
    const MONTH: i64 = 30 * DAY;
    const YEAR: i64 = 365 * DAY;

    match age {
        a if a < MINUTE => "now".into(),
        a if a < HOUR => format!("{}m", a / MINUTE),
        a if a < DAY => format!("{}h", a / HOUR),
        a if a < MONTH => format!("{}d", a / DAY),
        a if a < YEAR => format!("{}mo", a / MONTH),
        a => format!("{}y", a / YEAR),
    }
}

/// Seconds since the Unix epoch, or 0 if the clock is before it.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::{format_age, format_date};

    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;

    #[test]
    fn ages_read_in_the_largest_useful_unit() {
        let now = 1_000_000_000;

        assert_eq!(format_age(now, now), "now");
        assert_eq!(format_age(now - 30, now), "now");
        assert_eq!(format_age(now - 5 * MINUTE, now), "5m");
        assert_eq!(format_age(now - 2 * HOUR, now), "2h");
        assert_eq!(format_age(now - 3 * DAY, now), "3d");
        assert_eq!(format_age(now - 60 * DAY, now), "2mo");
        assert_eq!(format_age(now - 800 * DAY, now), "2y");
    }

    /// Each unit must hand over to the next exactly at its boundary, or an
    /// age like 59 minutes renders as "0h".
    #[test]
    fn units_change_over_cleanly() {
        let now = 1_000_000_000;

        assert_eq!(format_age(now - (MINUTE - 1), now), "now");
        assert_eq!(format_age(now - MINUTE, now), "1m");
        assert_eq!(format_age(now - (HOUR - 1), now), "59m");
        assert_eq!(format_age(now - HOUR, now), "1h");
        assert_eq!(format_age(now - (DAY - 1), now), "23h");
        assert_eq!(format_age(now - DAY, now), "1d");
    }

    /// Clock skew across machines routinely produces commits dated in the
    /// future. That must not render as a negative age.
    #[test]
    fn a_commit_from_the_future_does_not_render_nonsense() {
        let now = 1_000_000_000;
        let age = format_age(now + DAY, now);

        assert!(!age.contains('-'), "got {age:?}");
    }

    #[test]
    fn dates_are_formatted_in_utc() {
        assert_eq!(format_date(0), "1970-01-01 00:00");
        assert_eq!(format_date(1_767_225_600), "2026-01-01 00:00");
    }

    #[test]
    fn leap_days_are_handled() {
        // 2024-02-29T12:34:00Z
        assert_eq!(format_date(1_709_210_040), "2024-02-29 12:34");
    }

    #[test]
    fn the_end_of_a_year_does_not_roll_over_early() {
        // 2025-12-31T23:59:00Z
        assert_eq!(format_date(1_767_225_540), "2025-12-31 23:59");
    }

    /// git allows commit times before the epoch; they must not panic or produce
    /// nonsense, because a single bad commit would poison the whole list.
    #[test]
    fn dates_before_the_epoch_still_format() {
        assert_eq!(format_date(-86_400), "1969-12-31 00:00");
    }
}

//! The application: sidebar, commit graph, commit detail.

use std::collections::HashMap;
use std::path::PathBuf;

use egui::{Align, Color32, Layout, RichText, Sense, pos2, vec2};
use jg_git::{ChangeKind, DiffLine, FileChange, FileDiff, ObjectId, RefKind};

use crate::graph::{self, Metrics};
use crate::theme;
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
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());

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
        }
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

        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                if ui.button("Open repository…").clicked()
                    && let Some(path) = rfd::FileDialog::new().pick_folder()
                {
                    self.open(path);
                }

                if let Some(repo) = &self.repo {
                    ui.separator();
                    ui.label(RichText::new(repo.path.display().to_string()).strong());
                    if let Some(branch) = &repo.head.branch {
                        ui.label(RichText::new(format!("on {branch}")).color(theme::HEAD));
                    } else {
                        ui.label(RichText::new("detached HEAD").color(theme::REMOTE_BRANCH));
                    }
                    ui.label(RichText::new(format!("{} commits", repo.commits.len())).weak());
                }

                if self.opening {
                    ui.separator();
                    ui.spinner();
                    ui.label("reading history…");
                }
                ui.add_space(4.0);
            });
        });

        if let Some(error) = self.error.clone() {
            egui::Panel::top("error").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(error).color(theme::REMOVED));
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
        let Some(repo) = &self.repo else {
            ui.add_space(8.0);
            ui.label(RichText::new("No repository open.").weak());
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

                ui.add_space(6.0);
                ui.label(RichText::new(title).strong().weak());
                for entry in group {
                    let is_head =
                        kind == RefKind::LocalBranch && head.as_deref() == Some(&entry.name);
                    let color = match kind {
                        RefKind::LocalBranch if is_head => theme::HEAD,
                        RefKind::LocalBranch => theme::LOCAL_BRANCH,
                        RefKind::RemoteBranch => theme::REMOTE_BRANCH,
                        RefKind::Tag => theme::TAG,
                    };

                    // Marked with ASCII: egui's default font has no glyph for
                    // the obvious bullet characters, and a missing glyph draws
                    // as a tofu box.
                    let label = if is_head {
                        format!("* {}", entry.name)
                    } else {
                        format!("  {}", entry.name)
                    };
                    if ui
                        .selectable_label(false, RichText::new(label).color(color))
                        .clicked()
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

        let m = self.metrics;
        let rows = repo.commits.len();
        let gutter = m.width(repo.layout.lane_count);
        let background = ui.visuals().panel_fill;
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
                graph::paint(&painter, &segments, origin, &theme::GRAPH, &m);

                for i in range.clone() {
                    let Some(row) = repo.layout.rows.get(i) else {
                        continue;
                    };
                    let Some(commit) = repo.commits.get(i) else {
                        continue;
                    };
                    let y = m.row_y(i) + origin.y;

                    if self.selected == Some(i) || hover == Some(i) {
                        let fill = if self.selected == Some(i) {
                            ui.visuals().selection.bg_fill.gamma_multiply(0.35)
                        } else {
                            ui.visuals().widgets.hovered.bg_fill.gamma_multiply(0.20)
                        };
                        painter.rect_filled(
                            egui::Rect::from_min_size(
                                pos2(top.x, y - m.row_height / 2.0),
                                vec2(full, m.row_height),
                            ),
                            2.0,
                            fill,
                        );
                    }

                    let color = theme::GRAPH[usize::from(row.color) % theme::GRAPH.len()];
                    graph::paint_dot(
                        &painter,
                        pos2(m.lane_x(row.lane) + origin.x, y),
                        color,
                        background,
                        commit.parents.len() > 1,
                        &m,
                    );

                    let mut x = top.x + gutter;
                    for entry in repo.refs_by_row.get(&i).into_iter().flatten() {
                        let color = match entry.kind {
                            RefKind::LocalBranch => theme::LOCAL_BRANCH,
                            RefKind::RemoteBranch => theme::REMOTE_BRANCH,
                            RefKind::Tag => theme::TAG,
                        };
                        x = badge(&painter, pos2(x, y), &entry.name, color, ui);
                    }

                    let text = ui.visuals().text_color();
                    let weak = ui.visuals().weak_text_color();
                    let right = top.x + full;

                    // Laid out right to left so the author and date columns stay
                    // aligned and the summary takes whatever is left.
                    let date = format_date(commit.time);
                    let date_at = right - 8.0;
                    let date_width = painter
                        .text(
                            pos2(date_at, y),
                            egui::Align2::RIGHT_CENTER,
                            date,
                            egui::TextStyle::Monospace.resolve(ui.style()),
                            weak,
                        )
                        .width();
                    let author_at = date_at - date_width - 16.0;
                    let author_width = painter
                        .text(
                            pos2(author_at, y),
                            egui::Align2::RIGHT_CENTER,
                            &commit.author_name,
                            egui::TextStyle::Body.resolve(ui.style()),
                            weak,
                        )
                        .width();

                    let summary_end = author_at - author_width - 16.0;
                    painter
                        .with_clip_rect(egui::Rect::from_min_max(
                            pos2(x, y - m.row_height),
                            pos2(summary_end, y + m.row_height),
                        ))
                        .text(
                            pos2(x + 4.0, y),
                            egui::Align2::LEFT_CENTER,
                            &commit.summary,
                            egui::TextStyle::Body.resolve(ui.style()),
                            text,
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

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(&commit.summary).strong().size(15.0));
        });
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(commit.id.to_string()[..10].to_owned())
                    .monospace()
                    .color(theme::HUNK),
            );
            ui.label(
                RichText::new(format!(
                    "{} <{}>  ·  {}",
                    commit.author_name,
                    commit.author_email,
                    format_date(commit.time)
                ))
                .weak(),
            );
        });
        if !commit.body.is_empty() {
            ui.add_space(4.0);
            // Capped and scrolled: a long message would otherwise push the diff
            // down to a couple of visible lines, and the diff is what the pane
            // is for.
            egui::ScrollArea::vertical()
                .id_salt("body")
                .max_height(90.0)
                .show(ui, |ui| {
                    ui.label(RichText::new(&commit.body).weak());
                });
        }

        ui.add_space(6.0);
        ui.separator();

        let Some(changes) = self.detail.changes.clone() else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("reading changes…").weak());
            });
            return;
        };
        if changes.is_empty() {
            ui.label(RichText::new("No file changes.").weak());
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
                                ChangeKind::Added => ("+", theme::ADDED),
                                ChangeKind::Deleted => ("-", theme::REMOVED),
                                ChangeKind::Modified => ("~", theme::LOCAL_BRANCH),
                                ChangeKind::Renamed { .. } => (">", theme::TAG),
                            };
                            let selected = self.detail.file.as_deref() == Some(&change.path);

                            let label = ui.selectable_label(
                                selected,
                                RichText::new(format!("{mark} {}", change.path)).color(color),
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
        let Some(diff) = &self.detail.diff else {
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("reading diff…").weak());
                });
            });
            return;
        };

        if diff.binary {
            ui.label(RichText::new("Binary file.").weak());
            return;
        }
        if diff.lines.is_empty() {
            ui.label(RichText::new("No textual changes.").weak());
            return;
        }

        egui::ScrollArea::both()
            .id_salt("diff")
            .auto_shrink([false, false])
            .show_rows(
                ui,
                ui.text_style_height(&egui::TextStyle::Monospace),
                diff.lines.len(),
                |ui, range| {
                    // One line per row: without this the enclosing `horizontal_top`
                    // makes the whole diff flow sideways on a single line.
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);

                        for line in &diff.lines[range] {
                            let (prefix, text, color) = match line {
                                DiffLine::Hunk(t) => ("", t.as_str(), theme::HUNK),
                                DiffLine::Context(t) => {
                                    (" ", t.as_str(), ui.visuals().weak_text_color())
                                }
                                DiffLine::Added(t) => ("+", t.as_str(), theme::ADDED),
                                DiffLine::Removed(t) => ("-", t.as_str(), theme::REMOVED),
                            };
                            ui.label(
                                RichText::new(format!("{prefix}{text}"))
                                    .monospace()
                                    .color(color),
                            );
                        }
                    });
                },
            );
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

#[cfg(test)]
mod tests {
    use super::format_date;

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

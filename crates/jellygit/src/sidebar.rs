//! The refs: local branches, each remote's, tags and stashes. Branches are
//! grouped by the prefixes in their names; a click goes to the commit a ref
//! points at, and the eye beside one keeps it out of the history.
//!
//! What is folded is the app's setting, one for every tab, so a section
//! folded once stays folded.

use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jg_app::settings::Section;
use jg_app::tokens::{radius, space, text};
use jg_app::tree::{self, Node};
use jg_git::{ObjectId, RefKind};

use crate::assets::Icon;
use crate::tab::Tab;
use crate::theme::{ActivePalette as _, CODE_FONT};
use crate::ui;

const ROW_H: f32 = 26.0;
/// How far each folder level is indented.
const INDENT: f32 = 12.0;

/// Something in the sidebar that folds.
#[derive(Clone, Debug)]
pub enum Fold {
    Section(Section),
    Remote(String),
    /// A folder of refs: the list it is in and its path there,
    /// `branches/feature` or `remote/origin/feature`.
    Folder(String),
}

/// A ref as a leaf of the tree carries it.
#[derive(Clone)]
struct Leaf {
    full: String,
    short: String,
    kind: RefKind,
    target: ObjectId,
}

impl Tab {
    pub fn is_folded(&self, fold: &Fold) -> bool {
        match fold {
            Fold::Section(s) => self.collapsed.is(*s),
            Fold::Remote(name) => self.collapsed.is_remote(name),
            Fold::Folder(key) => self.collapsed.is_folder(key),
        }
    }

    pub fn sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(loaded) = self.loaded() else {
            return div().into_any_element();
        };
        let head = loaded.head.branch.clone();
        let refs = loaded.refs.clone();
        let remotes = loaded.remotes.clone();
        let submodules = loaded.submodules.clone();
        let leaves = |kind: RefKind, strip: &str| -> Vec<(String, Leaf)> {
            refs.iter()
                .filter(|r| r.kind == kind && r.name.starts_with(strip))
                .map(|r| {
                    let leaf = Leaf {
                        full: r.full_name(),
                        short: r.name.clone(),
                        kind: r.kind,
                        target: r.target,
                    };
                    (r.name[strip.len()..].to_owned(), leaf)
                })
                .collect()
        };

        let local = leaves(RefKind::LocalBranch, "");
        let new_branch = ui::icon_button("new-branch", Icon::Plus, cx)
            .test_support()
            .tooltip(|w, cx| Tooltip::new("New branch").build(w, cx))
            .on_click(cx.listener(|tab, _, window, cx| {
                cx.stop_propagation();
                tab.name_branch_here(window, cx);
            }))
            .into_any_element();
        let branches = self.ref_tree("branches", local.clone(), head.as_deref(), cx);
        let mut sections = vec![
            self.section(
                Fold::Section(Section::Branches),
                "branches",
                "Branches",
                Icon::Branch,
                local.len(),
                None,
                Some(new_branch),
                branches,
                cx,
            )
            .into_any_element(),
        ];
        for remote in &remotes {
            let theirs: Vec<(String, Leaf)> = refs
                .iter()
                .filter(|r| r.kind == RefKind::RemoteBranch)
                .filter_map(|r| {
                    let (of, branch) = jg_git::remote_of(&r.name, &remotes);
                    // `origin/HEAD` is the remote's default branch, already
                    // listed under its own name. No branch can be called HEAD.
                    (of == remote.as_str() && branch != "HEAD").then(|| {
                        let leaf = Leaf {
                            full: r.full_name(),
                            short: r.name.clone(),
                            kind: r.kind,
                            target: r.target,
                        };
                        (branch.to_owned(), leaf)
                    })
                })
                .collect();
            let all: Vec<String> = theirs.iter().map(|(_, l)| l.full.clone()).collect();
            let key = format!("remote/{remote}");
            let count = theirs.len();
            let tree = self.ref_tree(&key, theirs, None, cx);
            let section = self.section(
                Fold::Remote(remote.clone()),
                &key,
                remote,
                Icon::Cloud,
                count,
                Some(all),
                None,
                tree,
                cx,
            );
            let (tab, name) = (cx.entity().downgrade(), remote.clone());
            sections.push(
                section
                    .context_menu(move |menu, _, cx| match tab.upgrade() {
                        Some(t) => t.update(cx, |t, cx| t.remote_menu(name.clone(), menu, cx)),
                        None => menu,
                    })
                    .into_any_element(),
            );
        }
        sections.push(self.add_remote_row(cx));
        let tags = leaves(RefKind::Tag, "");
        if !tags.is_empty() {
            let all: Vec<String> = tags.iter().map(|(_, l)| l.full.clone()).collect();
            let count = tags.len();
            let tree = self.ref_tree("tags", tags, None, cx);
            sections.push(
                self.section(
                    Fold::Section(Section::Tags),
                    "tags",
                    "Tags",
                    Icon::Tag,
                    count,
                    Some(all),
                    None,
                    tree,
                    cx,
                )
                .into_any_element(),
            );
        }
        if !submodules.is_empty() {
            let count = submodules.len();
            let rows = self.submodule_rows(&submodules, cx);
            sections.push(
                self.section(
                    Fold::Section(Section::Submodules),
                    "submodules",
                    "Submodules",
                    Icon::Commit,
                    count,
                    None,
                    None,
                    rows,
                    cx,
                )
                .context_menu({
                    let tab = cx.entity().downgrade();
                    move |menu, _, cx| match tab.upgrade() {
                        Some(t) => t.update(cx, |t, cx| t.submodules_menu(menu, cx)),
                        None => menu,
                    }
                })
                .into_any_element(),
            );
        }
        let stashes = self.stash_rows(cx);
        let count = self.stashes.len();
        let stash = ui::icon_button("new-stash", Icon::Plus, cx)
            .test_support()
            .tooltip(|w, cx| Tooltip::new("Stash the working tree").build(w, cx))
            .on_click(cx.listener(|tab, _, window, cx| {
                cx.stop_propagation();
                tab.open_stash_dialog(window, cx);
            }))
            .into_any_element();
        sections.push(
            self.section(
                Fold::Section(Section::Stashes),
                "stashes",
                "Stashes",
                Icon::Stash,
                count,
                None,
                Some(stash),
                stashes,
                cx,
            )
            .into_any_element(),
        );

        v_flex()
            .id("sidebar")
            .size_full()
            .overflow_y_scroll()
            .gap(px(space::SP_4))
            .children(sections)
            .into_any_element()
    }

    /// A foldable card with a heading, a count and — for a whole remote or
    /// the tags — an eye that hides all of `hides` at once.
    #[allow(clippy::too_many_arguments)]
    fn section(
        &self,
        fold: Fold,
        id: &str,
        title: &str,
        icon: Icon,
        count: usize,
        hides: Option<Vec<String>>,
        action: Option<AnyElement>,
        body: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = *cx.palette();
        let folded = self.is_folded(&fold);
        let eye = hides.filter(|all| !all.is_empty()).map(|all| {
            let hidden = all.iter().all(|n| self.is_hidden(n));
            self.eye(format!("eye-{id}"), all, hidden, cx)
        });
        v_flex()
            .flex_none()
            .bg(p.bg_surface)
            .border_1()
            .border_color(p.border_subtle)
            .rounded(px(f32::from(radius::LG)))
            .py(px(space::SP_2))
            .child(
                h_flex()
                    .id(SharedString::from(format!("section-{id}")))
                    .test_support()
                    .h(px(ROW_H))
                    .px(px(space::SP_5))
                    .gap(px(space::SP_3))
                    .text_size(px(text::FS_11))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.fg_muted)
                    .hover(|r| r.text_color(p.fg_secondary))
                    .on_click(cx.listener(move |tab, _, _, cx| tab.toggle_fold(fold.clone(), cx)))
                    .child(
                        if folded {
                            Icon::Chevron
                        } else {
                            Icon::ChevronDown
                        }
                        .el(10.0, p.fg_muted),
                    )
                    .child(icon.el(12.0, p.fg_muted))
                    .child(
                        div()
                            .flex_1()
                            .child(SharedString::from(title.to_uppercase())),
                    )
                    .children(action)
                    .children(eye)
                    .child(
                        div()
                            .font_family(CODE_FONT)
                            .child(SharedString::from(count.to_string())),
                    ),
            )
            .when(!folded, |s| {
                s.children(body).when(count == 0, |s| {
                    s.child(
                        div()
                            .px(px(space::SP_6))
                            .py(px(space::SP_2))
                            .text_size(px(text::FS_12))
                            .text_color(p.fg_muted)
                            .child("None"),
                    )
                })
            })
    }

    /// The eye that hides `names` from the history, or shows them again. Open
    /// when they are shown, struck through when they are not.
    fn eye(
        &self,
        id: String,
        names: Vec<String>,
        hidden: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = *cx.palette();
        div()
            .id(SharedString::from(id))
            .test_support()
            .flex_none()
            .p(px(space::SP_1))
            .rounded(px(f32::from(radius::XS)))
            .hover(|b| b.bg(p.bg_active))
            .tooltip(move |w, cx| {
                Tooltip::new(if hidden {
                    "Show in the history"
                } else {
                    "Hide from the history"
                })
                .build(w, cx)
            })
            .on_click(cx.listener(move |tab, _, window, cx| {
                cx.stop_propagation();
                tab.set_hidden(names.clone(), !hidden, window, cx);
            }))
            .child(if hidden { Icon::EyeOff } else { Icon::Eye }.el(12.0, p.fg_muted))
            .into_any_element()
    }

    /// `items`, named by their labels, as a tree of folders.
    fn ref_tree(
        &self,
        key: &str,
        items: Vec<(String, Leaf)>,
        head: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let nodes = tree::build(items);
        let mut out = Vec::new();
        self.tree_rows(key, &nodes, 0, head, &mut out, cx);
        out
    }

    fn tree_rows(
        &self,
        key: &str,
        nodes: &[Node<Leaf>],
        depth: usize,
        head: Option<&str>,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let p = *cx.palette();
        for node in nodes {
            let indent = px(space::SP_5 + INDENT * depth as f32);
            match node {
                Node::Folder {
                    name,
                    path,
                    children,
                } => {
                    let folder = format!("{key}/{path}");
                    let fold = Fold::Folder(folder.clone());
                    let folded = self.is_folded(&fold);
                    let all: Vec<String> =
                        node.leaves().into_iter().map(|l| l.full.clone()).collect();
                    let hidden = all.iter().all(|n| self.is_hidden(n));
                    let eye = self.eye(format!("eye-folder-{folder}"), all, hidden, cx);
                    out.push(
                        h_flex()
                            .id(SharedString::from(format!("folder-{folder}")))
                            .test_support()
                            .h(px(ROW_H))
                            .pl(indent)
                            .pr(px(space::SP_5))
                            .gap(px(space::SP_3))
                            .text_size(px(text::FS_13))
                            .text_color(if hidden { p.fg_muted } else { p.fg_secondary })
                            .hover(|r| r.bg(p.bg_hover))
                            .on_click(
                                cx.listener(move |tab, _, _, cx| tab.toggle_fold(fold.clone(), cx)),
                            )
                            .child(
                                if folded {
                                    Icon::Chevron
                                } else {
                                    Icon::ChevronDown
                                }
                                .el(10.0, p.fg_muted),
                            )
                            .child(Icon::Folder.el(13.0, p.fg_muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(SharedString::from(name.clone())),
                            )
                            .child(eye)
                            .into_any_element(),
                    );
                    if !folded {
                        self.tree_rows(key, children, depth + 1, head, out, cx);
                    }
                }
                Node::Leaf { name, item } => {
                    let current = head == Some(item.short.as_str());
                    let hidden = self.is_hidden(&item.full);
                    let target = item.target;
                    // The checked-out branch cannot be hidden: HEAD is always
                    // a root of the walk.
                    let eye = (!current).then(|| {
                        self.eye(
                            format!("eye-{}", item.full),
                            vec![item.full.clone()],
                            hidden,
                            cx,
                        )
                    });
                    out.push(
                        h_flex()
                            .id(SharedString::from(format!("ref-{key}-{}", item.short)))
                            .test_support()
                            .relative()
                            .h(px(ROW_H))
                            .pl(indent + px(14.))
                            .pr(px(space::SP_5))
                            .gap(px(space::SP_3))
                            .font_family(CODE_FONT)
                            .text_size(px(text::FS_12))
                            .text_color(if current {
                                p.accent
                            } else if hidden {
                                p.fg_muted
                            } else {
                                p.fg_primary
                            })
                            .when(current, |r| {
                                r.font_weight(FontWeight::SEMIBOLD).bg(p.accent_soft).child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top_0()
                                        .bottom_0()
                                        .w(px(2.))
                                        .bg(p.accent),
                                )
                            })
                            .hover(|r| r.bg(p.bg_hover))
                            .on_click(
                                cx.listener(move |tab, _, _, cx| tab.go_to_commit(target, cx)),
                            )
                            .context_menu({
                                let tab = cx.entity().downgrade();
                                let (name, kind) = (item.short.clone(), item.kind);
                                move |menu, _, cx| match tab.upgrade() {
                                    Some(t) => t.update(cx, |t, cx| {
                                        t.ref_menu(name.clone(), kind, target, menu, cx)
                                    }),
                                    None => menu,
                                }
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(SharedString::from(name.clone())),
                            )
                            .children(eye)
                            .into_any_element(),
                    );
                }
            }
        }
    }

    fn stash_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = *cx.palette();
        let now = jg_app::present::now();
        self.stashes
            .iter()
            .map(|stash| {
                let id = stash.id;
                let mut title = format!("stash@{{{}}}  {}", stash.index, stash.message);
                if let Some(branch) = &stash.branch {
                    title.push_str(&format!("\non {branch}"));
                }
                let title = SharedString::from(title);
                let shown = id.is_some() && self.shown_stash == id;
                h_flex()
                    .id(SharedString::from(format!("stash-{}", stash.index)))
                    .test_support()
                    .tooltip(move |w, cx| Tooltip::new(title.clone()).build(w, cx))
                    .h(px(ROW_H))
                    .px(px(space::SP_6))
                    .gap(px(space::SP_3))
                    .text_size(px(text::FS_12))
                    .when(shown, |r| r.bg(p.bg_selected))
                    .hover(|r| r.bg(p.bg_hover))
                    .on_click(cx.listener(move |tab, _, _, cx| {
                        if let Some(id) = id {
                            tab.show_stash(id, cx);
                        }
                    }))
                    .context_menu({
                        let tab = cx.entity().downgrade();
                        let index = stash.index;
                        move |menu, _, cx| match tab.upgrade() {
                            Some(t) => t.update(cx, |t, cx| t.stash_menu(index, menu, cx)),
                            None => menu,
                        }
                    })
                    .child(
                        div()
                            .font_family(CODE_FONT)
                            .text_color(p.fg_muted)
                            .child(SharedString::from(format!("{{{}}}", stash.index))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(p.fg_secondary)
                            .child(SharedString::from(stash.message.clone())),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_family(CODE_FONT)
                            .text_size(px(text::FS_11))
                            .text_color(p.fg_muted)
                            .child(SharedString::from(jg_app::present::format_age(
                                stash.time, now,
                            ))),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// The submodules: each one's path, what is going on in it, a click that
    /// opens it in a tab of its own, and a right-click for what `git
    /// submodule` does to it — everything else about a submodule is a
    /// repository of its own, which a tab already shows.
    fn submodule_rows(
        &self,
        submodules: &[jg_git::SubmoduleEntry],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = *cx.palette();
        let root = self.loaded().map(|l| l.path.clone()).unwrap_or_default();
        submodules
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                let (moved, dirty) = self.submodule_shows(entry);
                // Both at once is the ordinary case for a submodule being
                // worked in, and they call for different things: both said.
                let mut notes = Vec::new();
                if moved {
                    notes.push("moved");
                }
                if dirty {
                    notes.push("changes inside");
                }
                // Not cloned overrides: an empty directory has nothing in it
                // to have moved or changed.
                let (note, color) = if !entry.cloned {
                    (Some("not cloned".to_owned()), p.fg_muted)
                } else if notes.is_empty() {
                    (None, p.fg_secondary)
                } else {
                    (Some(notes.join(" · ")), p.warning)
                };
                let tip: SharedString = match (&entry.url, entry.cloned) {
                    (_, false) => "Not cloned yet — right-click to clone it".into(),
                    (Some(url), _) => {
                        format!("Open in a tab  ·  {url}\nRight-click for more").into()
                    }
                    (None, _) => "Open in a tab\nRight-click for more".into(),
                };
                let path = root.join(&entry.path);
                let cloned = entry.cloned;
                let menu_entry = entry.clone();
                h_flex()
                    .id(("submodule", i))
                    .test_support()
                    .h(px(ROW_H))
                    .px(px(space::SP_6))
                    .gap(px(space::SP_3))
                    .font_family(CODE_FONT)
                    .text_size(px(text::FS_12))
                    .text_color(color)
                    .hover(|r| r.bg(p.bg_hover))
                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        if cloned {
                            cx.emit(crate::tab::Event::OpenSubmodule(path.clone()));
                        }
                    }))
                    .context_menu({
                        let tab = cx.entity().downgrade();
                        move |menu, _, cx| match tab.upgrade() {
                            Some(t) => {
                                t.update(cx, |t, cx| t.submodule_menu(&menu_entry, menu, cx))
                            }
                            None => menu,
                        }
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(entry.path.clone())),
                    )
                    .children(note.map(|n| {
                        div()
                            .flex_none()
                            .font_family(crate::theme::UI_FONT)
                            .text_size(px(text::FS_11))
                            .text_color(p.fg_muted)
                            .child(SharedString::from(n))
                    }))
                    .into_any_element()
            })
            .collect()
    }

    /// The row after the remotes that adds another.
    fn add_remote_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = *cx.palette();
        h_flex()
            .id("add-remote")
            .cursor_pointer()
            .test_support()
            .h(px(ROW_H))
            .px(px(space::SP_5))
            .gap(px(space::SP_3))
            .rounded(px(f32::from(radius::SM)))
            .text_size(px(text::FS_12))
            .text_color(p.fg_secondary)
            .hover(|r| r.bg(p.bg_hover).text_color(p.fg_primary))
            .on_click(cx.listener(|tab, _, window, cx| tab.edit_remote("add", None, window, cx)))
            .child(Icon::Plus.el(12.0, p.fg_muted))
            .child("Add a remote…")
            .into_any_element()
    }
}

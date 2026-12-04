//! The refs: local branches, each remote's, tags and stashes. Branches are
//! grouped by the prefixes in their names; a click goes to the commit a ref
//! points at, and the eye beside one keeps it out of the history.
//!
//! What is folded is the app's setting, shared with the egui app's sidebar,
//! so a section folded once stays folded.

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
        let leaves = |kind: RefKind, strip: &str| -> Vec<(String, Leaf)> {
            refs.iter()
                .filter(|r| r.kind == kind && r.name.starts_with(strip))
                .map(|r| {
                    let leaf = Leaf {
                        full: r.full_name(),
                        short: r.name.clone(),
                        target: r.target,
                    };
                    (r.name[strip.len()..].to_owned(), leaf)
                })
                .collect()
        };

        let local = leaves(RefKind::LocalBranch, "");
        let mut sections = vec![self.section(
            Fold::Section(Section::Branches),
            "branches",
            "Branches",
            Icon::Branch,
            local.len(),
            None,
            self.ref_tree("branches", local, head.as_deref(), cx),
            cx,
        )];
        for remote in &remotes {
            let theirs = leaves(RefKind::RemoteBranch, &format!("{remote}/"));
            let all: Vec<String> = theirs.iter().map(|(_, l)| l.full.clone()).collect();
            let key = format!("remote/{remote}");
            let count = theirs.len();
            let tree = self.ref_tree(&key, theirs, None, cx);
            sections.push(self.section(
                Fold::Remote(remote.clone()),
                &key,
                remote,
                Icon::Cloud,
                count,
                Some(all),
                tree,
                cx,
            ));
        }
        let tags = leaves(RefKind::Tag, "");
        if !tags.is_empty() {
            let all: Vec<String> = tags.iter().map(|(_, l)| l.full.clone()).collect();
            let count = tags.len();
            let tree = self.ref_tree("tags", tags, None, cx);
            sections.push(self.section(
                Fold::Section(Section::Tags),
                "tags",
                "Tags",
                Icon::Tag,
                count,
                Some(all),
                tree,
                cx,
            ));
        }
        let stashes = self.stash_rows(cx);
        let count = self.stashes.len();
        sections.push(self.section(
            Fold::Section(Section::Stashes),
            "stashes",
            "Stashes",
            Icon::Stash,
            count,
            None,
            stashes,
            cx,
        ));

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
        body: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
            .into_any_element()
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
        self.stashes
            .iter()
            .map(|stash| {
                let id = stash.id;
                let shown = id.is_some() && self.shown_stash == id;
                h_flex()
                    .id(SharedString::from(format!("stash-{}", stash.index)))
                    .test_support()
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
                    .child(
                        div()
                            .font_family(CODE_FONT)
                            .text_color(p.fg_muted)
                            .child(SharedString::from(format!("{{{}}}", stash.index))),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(p.fg_secondary)
                            .child(SharedString::from(stash.message.clone())),
                    )
                    .into_any_element()
            })
            .collect()
    }
}

//! The refs: local branches, each remote's, tags and stashes. Branches are
//! grouped by the prefixes in their names, and a click goes to the commit a
//! ref points at.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jg_app::tokens::{radius, space, text};
use jg_app::tree::{self, Node};
use jg_git::{ObjectId, RefEntry, RefKind};

use crate::assets::Icon;
use crate::tab::Tab;
use crate::theme::{ActivePalette as _, CODE_FONT};

const ROW_H: f32 = 26.0;
/// How far each folder level is indented.
const INDENT: f32 = 12.0;

impl Tab {
    pub fn sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(loaded) = self.loaded() else {
            return div().into_any_element();
        };
        let head = loaded.head.branch.clone();
        let refs = loaded.refs.clone();
        let remotes = loaded.remotes.clone();

        let local: Vec<&RefEntry> = refs
            .iter()
            .filter(|r| r.kind == RefKind::LocalBranch)
            .collect();
        let tags: Vec<&RefEntry> = refs.iter().filter(|r| r.kind == RefKind::Tag).collect();

        let mut sections = vec![self.section(
            "branches",
            "Branches",
            Icon::Branch,
            local.len(),
            self.ref_tree("branches", &local, |r| r.name.clone(), head.as_deref(), cx),
            cx,
        )];
        for remote in &remotes {
            let prefix = format!("{remote}/");
            let theirs: Vec<&RefEntry> = refs
                .iter()
                .filter(|r| r.kind == RefKind::RemoteBranch && r.name.starts_with(&prefix))
                .collect();
            let key = format!("remote:{remote}");
            let tree = self.ref_tree(
                &key,
                &theirs,
                |r| r.name[prefix.len()..].to_owned(),
                None,
                cx,
            );
            sections.push(self.section(&key, remote, Icon::Cloud, theirs.len(), tree, cx));
        }
        if !tags.is_empty() {
            let tree = self.ref_tree("tags", &tags, |r| r.name.clone(), None, cx);
            sections.push(self.section("tags", "Tags", Icon::Tag, tags.len(), tree, cx));
        }
        let stashes = self.stash_rows(cx);
        let stash_count = self.stashes.len();
        sections.push(self.section("stashes", "Stashes", Icon::Stash, stash_count, stashes, cx));

        v_flex()
            .id("sidebar")
            .size_full()
            .overflow_y_scroll()
            .gap(px(space::SP_4))
            .children(sections)
            .into_any_element()
    }

    /// A foldable card with a heading and a count.
    fn section(
        &self,
        key: &str,
        title: &str,
        icon: Icon,
        count: usize,
        body: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = *cx.palette();
        let folded = self.folded.contains(key);
        let key = key.to_owned();
        v_flex()
            .flex_none()
            .bg(p.bg_surface)
            .border_1()
            .border_color(p.border_subtle)
            .rounded(px(f32::from(radius::LG)))
            .py(px(space::SP_2))
            .child(
                h_flex()
                    .id(SharedString::from(format!("section-{key}")))
                    .test_support()
                    .h(px(ROW_H))
                    .px(px(space::SP_5))
                    .gap(px(space::SP_3))
                    .text_size(px(text::FS_11))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.fg_muted)
                    .hover(|r| r.text_color(p.fg_secondary))
                    .on_click(cx.listener(move |tab, _, _, cx| tab.toggle_folded(key.clone(), cx)))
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

    /// `refs` as a tree of folders, named by `label`.
    fn ref_tree(
        &self,
        key: &str,
        refs: &[&RefEntry],
        label: impl Fn(&RefEntry) -> String,
        head: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let nodes = tree::build(refs.iter().map(|r| (label(r), (r.name.clone(), r.target))));
        let mut out = Vec::new();
        self.tree_rows(key, &nodes, 0, head, &mut out, cx);
        out
    }

    fn tree_rows(
        &self,
        key: &str,
        nodes: &[Node<(String, ObjectId)>],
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
                    let fold = format!("{key}/{path}");
                    let folded = self.folded.contains(&fold);
                    out.push(
                        h_flex()
                            .id(SharedString::from(format!("folder-{fold}")))
                            .h(px(ROW_H))
                            .pl(indent)
                            .pr(px(space::SP_5))
                            .gap(px(space::SP_3))
                            .text_size(px(text::FS_13))
                            .text_color(p.fg_secondary)
                            .hover(|r| r.bg(p.bg_hover))
                            .on_click(
                                cx.listener(move |tab, _, _, cx| {
                                    tab.toggle_folded(fold.clone(), cx)
                                }),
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
                                    .min_w_0()
                                    .truncate()
                                    .child(SharedString::from(name.clone())),
                            )
                            .into_any_element(),
                    );
                    if !folded {
                        self.tree_rows(key, children, depth + 1, head, out, cx);
                    }
                }
                Node::Leaf { name, item } => {
                    let (full, target) = item.clone();
                    let current = head == Some(full.as_str());
                    out.push(
                        h_flex()
                            .id(SharedString::from(format!("ref-{key}-{full}")))
                            .test_support()
                            .relative()
                            .h(px(ROW_H))
                            .pl(indent + px(14.))
                            .pr(px(space::SP_5))
                            .gap(px(space::SP_3))
                            .font_family(CODE_FONT)
                            .text_size(px(text::FS_12))
                            .text_color(if current { p.accent } else { p.fg_primary })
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
                                    .min_w_0()
                                    .truncate()
                                    .child(SharedString::from(name.clone())),
                            )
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
                h_flex()
                    .h(px(ROW_H))
                    .px(px(space::SP_6))
                    .gap(px(space::SP_3))
                    .text_size(px(text::FS_12))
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

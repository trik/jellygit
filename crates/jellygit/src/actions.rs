//! What can be done to a commit, a ref, a remote or a stash: the buttons and
//! menus that offer it, and the dialogs that ask before it is done.
//!
//! The list of commit actions, their wording and when each is allowed are
//! `jg_app::actions`.

use std::collections::HashSet;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jg_app::actions::{CommitAction, head_line};
use jg_app::present::short_hash;
use jg_app::tokens::{space, text};
use jg_app::worker::Write;
use jg_git::{Integrate, ObjectId, RefKind, Reset, Stash};

use crate::tab::Tab;
use crate::theme::{ActivePalette as _, CODE_FONT};
use crate::ui;
use crate::ui::Off as _;

/// What the platform calls its file manager, for the item that opens one.
const REVEAL: &str = if cfg!(target_os = "macos") {
    "Reveal in Finder"
} else if cfg!(target_os = "windows") {
    "Show in Explorer"
} else {
    "Show in file manager"
};

/// A menu item that puts `text` on the clipboard, and says so.
fn copy_item(label: &'static str, text: String, tab: &WeakEntity<Tab>) -> PopupMenuItem {
    let tab = tab.clone();
    PopupMenuItem::new(label).on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        if let Some(t) = tab.upgrade() {
            t.update(cx, |t, cx| {
                t.note = Some(format!("Copied {text}").into());
                cx.notify();
            });
        }
    })
}

/// Something a menu item does to the tab it was opened from.
type TabAction = Box<dyn Fn(&mut Tab, &mut Window, &mut Context<Tab>)>;

/// A write that cannot be undone, and what the dialog asking about it says.
pub struct Confirm {
    pub title: &'static str,
    /// What it is done to, set as code under the title.
    pub subject: String,
    pub says: &'static str,
    /// The button that does it.
    pub label: &'static str,
    pub write: Write,
}

/// A remote being added or changed, and what has been typed about it.
pub enum RemoteEdit {
    Add {
        name: Entity<InputState>,
        url: Entity<InputState>,
    },
    Url {
        remote: String,
        url: Entity<InputState>,
    },
    Rename {
        remote: String,
        to: Entity<InputState>,
    },
    Remove {
        remote: String,
    },
}

/// The dialogs a commit, a ref or a remote can open, and the cache that says
/// which commits are on the checked-out branch.
#[derive(Default)]
pub struct Acts {
    /// New branch: the name box, where it starts (`None` is HEAD) and what
    /// the dialog calls that.
    pub naming: Option<(Entity<InputState>, Option<String>, String)>,
    /// New tag: on which commit, its name and its message.
    pub tagging: Option<(ObjectId, Entity<InputState>, Entity<InputState>)>,
    /// Edit message: of which commit, its summary and its body.
    pub rewording: Option<(ObjectId, Entity<InputState>, Entity<TextareaState>)>,
    pub resetting: Option<ObjectId>,
    /// Rebase onto: the commit, and what to call it.
    pub rebasing: Option<(ObjectId, String)>,
    pub remote: Option<RemoteEdit>,
    /// A write that cannot be undone, held until it is confirmed.
    pub confirming: Option<Confirm>,
    /// The list of stashes, on Ctrl+S.
    pub stashes: bool,
    /// `HEAD`'s line, for the walk it was worked out over.
    head_line: Option<(u64, Option<ObjectId>, HashSet<ObjectId>)>,
}

impl Tab {
    /// Whether `id` is `HEAD` or behind it: a commit that can be reworded.
    /// Worked out once per walk and `HEAD`, not per frame.
    pub fn on_head_line(&mut self, id: ObjectId) -> bool {
        let Some(loaded) = self.loaded() else {
            return false;
        };
        let key = (loaded.generation, loaded.head.target);
        let fresh = self
            .acts
            .head_line
            .as_ref()
            .is_some_and(|(g, h, _)| (*g, *h) == key);
        if !fresh {
            let line = head_line(&loaded.commits, loaded.head.target);
            self.acts.head_line = Some((key.0, key.1, line));
        }
        self.acts
            .head_line
            .as_ref()
            .is_some_and(|(_, _, line)| line.contains(&id))
    }

    /// The checked-out branch, as the dialogs name it.
    fn branch_name(&self) -> String {
        self.loaded()
            .and_then(|l| l.head.branch.clone())
            .unwrap_or_else(|| "HEAD".to_owned())
    }

    pub fn commit_action(
        &mut self,
        id: ObjectId,
        action: CommitAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            CommitAction::Checkout => self.write(Write::Checkout(id.to_string()), cx),
            CommitAction::Revert => self.write(Write::Revert(id), cx),
            CommitAction::CherryPick => self.write(Write::CherryPick(id), cx),
            CommitAction::Branch => {
                self.name_branch(Some(id.to_string()), short_hash(&id), window, cx)
            }
            CommitAction::Reword => {
                let details = self
                    .loaded()
                    .and_then(|l| l.commits.iter().find(|c| c.id == id))
                    .and_then(|c| c.details.clone());
                let (summary_text, body_text) =
                    details.map(|d| (d.summary, d.body)).unwrap_or_default();
                let summary = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("Summary")
                        .default_value(summary_text)
                });
                let body = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .rows(6)
                        .placeholder("Describe what changed and why.")
                        .default_value(body_text)
                });
                summary.update(cx, |s, cx| s.focus(window, cx));
                self.acts.rewording = Some((id, summary, body));
            }
            CommitAction::Tag => {
                let name = cx.new(|cx| InputState::new(window, cx).placeholder("v1.0.0"));
                let message =
                    cx.new(|cx| InputState::new(window, cx).placeholder("message (optional)"));
                self.confirm_on_enter(&name, window, cx, |t, cx| t.answer_tag(true, cx));
                self.confirm_on_enter(&message, window, cx, |t, cx| t.answer_tag(true, cx));
                name.update(cx, |n, cx| n.focus(window, cx));
                self.acts.tagging = Some((id, name, message));
            }
            CommitAction::Reset => {
                self.acts.resetting = Some(id);
                self.focus_dialog = true;
            }
            CommitAction::Rebase => {
                self.acts.rebasing = Some((id, short_hash(&id)));
                self.focus_dialog = true;
            }
            CommitAction::CopyHash => {
                cx.write_to_clipboard(ClipboardItem::new_string(id.to_string()));
                self.note = Some(format!("Copied {}", short_hash(&id)).into());
            }
        }
        cx.notify();
    }

    /// Enter in `input` answers the dialog it is in, as its button would.
    pub(crate) fn confirm_on_enter(
        &mut self,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
        answer: impl Fn(&mut Tab, &mut Context<Tab>) + 'static,
    ) {
        self.subscriptions
            .push(cx.subscribe_in(input, window, move |tab, _, e, _, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    answer(tab, cx);
                }
            }));
    }

    /// Open the new-branch dialog: from `start` (`None` is HEAD), which the
    /// dialog calls `from`.
    pub fn name_branch(
        &mut self,
        start: Option<String>,
        from: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("branch name"));
        self.confirm_on_enter(&name, window, cx, |t, cx| t.answer_branch(true, cx));
        name.update(cx, |n, cx| n.focus(window, cx));
        self.acts.naming = Some((name, start, from));
        cx.notify();
    }

    /// A new branch at the selected commit, or at HEAD with none selected.
    pub fn name_branch_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self
            .selected
            .and_then(|i| self.loaded()?.commits.get(i))
            .map(|c| c.id);
        match selected {
            Some(id) => self.name_branch(Some(id.to_string()), short_hash(&id), window, cx),
            None => self.name_branch(None, "HEAD".to_owned(), window, cx),
        }
    }

    pub fn answer_branch(&mut self, create: bool, cx: &mut Context<Self>) {
        let Some((input, start, _)) = &self.acts.naming else {
            return;
        };
        let name = input.read(cx).value().trim().to_owned();
        // Enter as well as the button: neither makes a branch with no name.
        if create && name.is_empty() {
            return;
        }
        let start = start.clone();
        self.acts.naming = None;
        if create {
            self.write(Write::CreateBranch { name, start }, cx);
        }
        cx.notify();
    }

    pub fn answer_tag(&mut self, create: bool, cx: &mut Context<Self>) {
        let Some((target, name, message)) = &self.acts.tagging else {
            return;
        };
        let (target, name, message) = (
            *target,
            name.read(cx).value().trim().to_owned(),
            message.read(cx).value().trim().to_owned(),
        );
        if create && name.is_empty() {
            return;
        }
        self.acts.tagging = None;
        if create {
            let message = (!message.is_empty()).then_some(message);
            self.write(
                Write::CreateTag {
                    name,
                    target,
                    message,
                },
                cx,
            );
        }
        cx.notify();
    }

    pub fn answer_reword(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some((id, summary, body)) = &self.acts.rewording else {
            return;
        };
        let (id, summary, body) = (
            *id,
            summary.read(cx).value().trim().to_owned(),
            body.read(cx).value().trim().to_owned(),
        );
        if save && summary.is_empty() {
            return;
        }
        self.acts.rewording = None;
        if save {
            self.write(Write::Reword { id, summary, body }, cx);
        }
        cx.notify();
    }

    pub fn answer_reset(&mut self, how: Option<Reset>, cx: &mut Context<Self>) {
        if let Some(id) = self.acts.resetting.take()
            && let Some(how) = how
        {
            self.write(Write::ResetTo { id, how }, cx);
        }
        cx.notify();
    }

    /// Ask before `confirm`'s write: it happens only on its button.
    pub fn confirm(&mut self, confirm: Confirm, cx: &mut Context<Self>) {
        self.acts.confirming = Some(confirm);
        self.focus_dialog = true;
        cx.notify();
    }

    pub fn answer_confirm(&mut self, yes: bool, cx: &mut Context<Self>) {
        if let Some(confirm) = self.acts.confirming.take()
            && yes
        {
            self.write(confirm.write, cx);
        }
        cx.notify();
    }

    pub fn answer_rebase(&mut self, rebase: bool, cx: &mut Context<Self>) {
        if let Some((onto, label)) = self.acts.rebasing.take()
            && rebase
        {
            self.write(
                Write::Integrate {
                    onto,
                    how: Integrate::Rebase,
                    label,
                },
                cx,
            );
        }
        cx.notify();
    }

    /// Open the remote dialog for `edit`: add, change the URL, rename or remove.
    pub fn edit_remote(
        &mut self,
        edit: &str,
        remote: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut field = |placeholder: &'static str, value: String, cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let url_of = |r: &str| {
            self.loaded()
                .and_then(|l| l.remote_urls.get(r).cloned())
                .unwrap_or_default()
        };
        let edit = match (edit, remote) {
            ("url", Some(remote)) => {
                let url = field("https://… or git@…", url_of(&remote), cx);
                RemoteEdit::Url { remote, url }
            }
            ("rename", Some(remote)) => {
                let to = field("name", remote.clone(), cx);
                RemoteEdit::Rename { remote, to }
            }
            ("remove", Some(remote)) => {
                self.focus_dialog = true;
                RemoteEdit::Remove { remote }
            }
            _ => RemoteEdit::Add {
                name: field("name — origin, upstream", String::new(), cx),
                url: field("https://… or git@…", String::new(), cx),
            },
        };
        // Enter in any of its boxes answers it; the first box has the cursor.
        let boxes: Vec<Entity<InputState>> = match &edit {
            RemoteEdit::Add { name, url } => vec![name.clone(), url.clone()],
            RemoteEdit::Url { url, .. } => vec![url.clone()],
            RemoteEdit::Rename { to, .. } => vec![to.clone()],
            RemoteEdit::Remove { .. } => Vec::new(),
        };
        for b in &boxes {
            self.confirm_on_enter(b, window, cx, |t, cx| t.answer_remote(true, cx));
        }
        if let Some(first) = boxes.first() {
            first.update(cx, |f, cx| f.focus(window, cx));
        }
        self.acts.remote = Some(edit);
        cx.notify();
    }

    /// What the remote dialog would send, once it is filled in.
    fn remote_write(&self, cx: &App) -> Option<Write> {
        let typed = |i: &Entity<InputState>| i.read(cx).value().trim().to_owned();
        match self.acts.remote.as_ref()? {
            RemoteEdit::Add { name, url } => {
                let (name, url) = (typed(name), typed(url));
                (!name.is_empty() && !url.is_empty()).then_some(Write::RemoteAdd { name, url })
            }
            RemoteEdit::Url { remote, url } => {
                let url = typed(url);
                (!url.is_empty()).then(|| Write::RemoteSetUrl {
                    name: remote.clone(),
                    url,
                })
            }
            RemoteEdit::Rename { remote, to } => {
                let to = typed(to);
                (!to.is_empty()).then(|| Write::RemoteRename {
                    from: remote.clone(),
                    to,
                })
            }
            RemoteEdit::Remove { remote } => Some(Write::RemoteRemove(remote.clone())),
        }
    }

    pub fn answer_remote(&mut self, confirm: bool, cx: &mut Context<Self>) {
        let write = self.remote_write(cx);
        if confirm && write.is_none() {
            return;
        }
        self.acts.remote = None;
        if let Some(write) = write.filter(|_| confirm) {
            self.write(write, cx);
        }
        cx.notify();
    }

    /// The commit pane's buttons for `id`.
    pub fn commit_buttons(&mut self, id: ObjectId, cx: &mut Context<Self>) -> AnyElement {
        let on_branch = self.on_head_line(id);
        let ready = !self.busy;
        h_flex()
            .flex_wrap()
            .gap(px(space::SP_2))
            .children(CommitAction::ALL.into_iter().map(|action| {
                let button = Button::new(SharedString::from(format!("act-{action:?}")))
                    .cursor_pointer()
                    .small()
                    .label(action.label())
                    .tooltip(if action == CommitAction::CopyHash {
                        id.to_string()
                    } else {
                        action.hint(on_branch).to_owned()
                    })
                    .off(!action.enabled(ready, on_branch))
                    .on_click(cx.listener(move |tab, _, window, cx| {
                        tab.commit_action(id, action, window, cx)
                    }));
                if action == CommitAction::CopyHash {
                    button.ghost()
                } else {
                    button.outline()
                }
            }))
            .into_any_element()
    }

    /// The menu on a history row: the same actions, for that row's commit.
    pub fn commit_menu(
        &mut self,
        id: ObjectId,
        menu: PopupMenu,
        cx: &mut Context<Self>,
    ) -> PopupMenu {
        let on_branch = self.on_head_line(id);
        let ready = !self.busy;
        let tab = cx.entity().downgrade();
        let mut menu = menu;
        for action in CommitAction::ALL {
            if action == CommitAction::CopyHash {
                menu = menu.separator();
            }
            let tab = tab.clone();
            let enabled = action.enabled(ready, on_branch);
            // A menu item has no tooltip: one that is off says why beneath
            // itself.
            let item = if enabled {
                PopupMenuItem::new(action.label())
            } else {
                let hint = action.hint(on_branch);
                PopupMenuItem::element(move |_, cx| {
                    let p = cx.palette();
                    v_flex().max_w(px(280.)).child(action.label()).child(
                        div()
                            .text_size(px(text::FS_11))
                            .text_color(p.fg_muted)
                            .child(hint),
                    )
                })
            };
            menu = menu.item(item.disabled(!enabled).on_click(move |_, window, cx| {
                if let Some(t) = tab.upgrade() {
                    t.update(cx, |t, cx| t.commit_action(id, action, window, cx));
                }
            }));
        }
        menu
    }

    /// The menu on a ref in the sidebar.
    pub fn ref_menu(
        &mut self,
        name: String,
        kind: RefKind,
        target: ObjectId,
        menu: PopupMenu,
        cx: &mut Context<Self>,
    ) -> PopupMenu {
        let head = self.loaded().and_then(|l| l.head.branch.clone());
        let is_head = kind == RefKind::LocalBranch && head.as_deref() == Some(name.as_str());
        let branch = self.branch_name();
        let ready = !self.busy;
        let tab = cx.entity().downgrade();
        let act = |f: TabAction| {
            let tab = tab.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                if let Some(t) = tab.upgrade() {
                    t.update(cx, |t, cx| f(t, window, cx));
                }
            }
        };
        let mut menu = menu;
        if !is_head {
            // A remote branch is checked out as a local one: checking out
            // the remote ref itself would leave `HEAD` detached.
            let remote = kind == RefKind::RemoteBranch;
            let n = name.clone();
            menu = menu.item(
                PopupMenuItem::new("Check out")
                    .disabled(!ready)
                    .on_click(act(Box::new(move |t, _, cx| {
                        let write = if remote {
                            Write::CheckoutRemote(n.clone())
                        } else {
                            Write::Checkout(n.clone())
                        };
                        t.write(write, cx)
                    }))),
            );
        }
        let n = name.clone();
        menu = menu.item(
            PopupMenuItem::new("New branch from here…").on_click(act(Box::new(
                move |t, window, cx| t.name_branch(Some(n.clone()), n.clone(), window, cx),
            ))),
        );
        if !is_head && matches!(kind, RefKind::LocalBranch | RefKind::RemoteBranch) {
            let n = name.clone();
            menu = menu.item(
                PopupMenuItem::new(format!("Rebase {branch} onto this")).on_click(act(Box::new(
                    move |t, _, cx| {
                        t.acts.rebasing = Some((target, n.clone()));
                        t.focus_dialog = true;
                        cx.notify();
                    },
                ))),
            );
        }
        if kind == RefKind::Tag {
            let n = name.clone();
            menu =
                menu.separator()
                    .item(
                        PopupMenuItem::new("Delete tag")
                            .disabled(!ready)
                            .on_click(act(Box::new(move |t, _, cx| {
                                t.write(Write::DeleteTag(n.clone()), cx)
                            }))),
                    );
        }
        if kind == RefKind::LocalBranch && !is_head {
            let (a, b) = (name.clone(), name.clone());
            menu = menu
                .separator()
                .item(
                    PopupMenuItem::new("Delete")
                        .disabled(!ready)
                        .on_click(act(Box::new(move |t, _, cx| {
                            t.write(
                                Write::DeleteBranch {
                                    name: a.clone(),
                                    force: false,
                                },
                                cx,
                            )
                        }))),
                )
                .item(
                    PopupMenuItem::new("Delete even if unmerged…")
                        .danger()
                        .disabled(!ready)
                        .on_click(act(Box::new(move |t, _, cx| {
                            t.confirm(
                                Confirm {
                                    title: "Delete a branch that is not merged",
                                    subject: b.clone(),
                                    says: "Its commits that are on no other branch stop being on any. \
                                           git keeps them for a while, but nothing here will show them again.",
                                    label: "Delete",
                                    write: Write::DeleteBranch {
                                        name: b.clone(),
                                        force: true,
                                    },
                                },
                                cx,
                            )
                        }))),
                );
        }
        menu
    }

    /// The menu on a remote's heading in the sidebar.
    pub fn remote_menu(
        &mut self,
        remote: String,
        menu: PopupMenu,
        cx: &mut Context<Self>,
    ) -> PopupMenu {
        let tab = cx.entity().downgrade();
        let item = |label: &'static str, edit: &'static str, remote: Option<String>| {
            let tab = tab.clone();
            PopupMenuItem::new(label).on_click(move |_, window, cx| {
                if let Some(t) = tab.upgrade() {
                    t.update(cx, |t, cx| t.edit_remote(edit, remote.clone(), window, cx));
                }
            })
        };
        menu.item(item("Change URL…", "url", Some(remote.clone())))
            .item(item("Rename…", "rename", Some(remote.clone())))
            .item(item("Remove", "remove", Some(remote)))
            .separator()
            .item(item("Add a remote…", "add", None))
    }

    /// The menu on a stash, and the buttons in its header: put the work back
    /// and forget it, put it back and keep it, or throw it away.
    pub fn stash_menu(
        &mut self,
        index: usize,
        menu: PopupMenu,
        cx: &mut Context<Self>,
    ) -> PopupMenu {
        let ready = !self.busy;
        let tab = cx.entity().downgrade();
        let item = |label: &'static str, write: fn(usize) -> Write| {
            let tab = tab.clone();
            PopupMenuItem::new(label)
                .disabled(!ready)
                .on_click(move |_, _, cx| {
                    if let Some(t) = tab.upgrade() {
                        t.update(cx, |t, cx| t.write(write(index), cx));
                    }
                })
        };
        menu.item(item("Pop", pop))
            .item(item("Apply", apply))
            .item(item("Drop", drop_stash))
    }

    /// The menu on a submodule in the sidebar: open it, bring it to the
    /// commit recorded here or to its upstream's latest, and the rest of what
    /// `git submodule` does to one.
    pub fn submodule_menu(
        &mut self,
        entry: &jg_git::SubmoduleEntry,
        menu: PopupMenu,
        cx: &mut Context<Self>,
    ) -> PopupMenu {
        let ready = !self.busy;
        let tab = cx.entity().downgrade();
        let act = |f: TabAction| {
            let tab = tab.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                if let Some(t) = tab.upgrade() {
                    t.update(cx, |t, cx| f(t, window, cx));
                }
            }
        };
        let write = |label: &'static str, write: fn(Vec<String>) -> Write, path: &str| {
            let path = path.to_owned();
            PopupMenuItem::new(label)
                .disabled(!ready)
                .on_click(act(Box::new(move |t, _, cx| {
                    t.write(write(vec![path.clone()]), cx)
                })))
        };
        let path = entry.path.clone();
        let full = self.loaded().map(|l| l.path.join(&entry.path));
        let mut menu = menu;
        if entry.cloned {
            if let Some(full) = full.clone() {
                menu = menu
                    .item(PopupMenuItem::new("Open in a tab").on_click(act(Box::new(
                        move |_, _, cx| cx.emit(crate::tab::Event::OpenSubmodule(full.clone())),
                    ))))
                    .separator();
            }
            menu = menu
                .item(write(
                    "Update to the recorded commit",
                    Write::SubmoduleUpdate,
                    &path,
                ))
                .item(write(
                    "Update to upstream's latest",
                    Write::SubmoduleUpdateRemote,
                    &path,
                ));
        } else {
            menu = menu.item(write("Clone it", Write::SubmoduleUpdate, &path));
        }
        menu = menu
            .item(write(
                "Sync its URL from .gitmodules",
                Write::SubmoduleSync,
                &path,
            ))
            .separator()
            .item(copy_item("Copy path", path.clone(), &tab));
        if let Some(url) = entry.url.clone() {
            menu = menu.item(copy_item("Copy URL", url, &tab));
        }
        if entry.cloned {
            if let Some(full) = full {
                menu = menu.item(
                    PopupMenuItem::new(REVEAL).on_click(move |_, _, cx| cx.reveal_path(&full)),
                );
            }
            let (a, b) = (path.clone(), path);
            menu = menu
                .separator()
                .item(
                    PopupMenuItem::new("Deinitialize")
                        .disabled(!ready)
                        .on_click(act(Box::new(move |t, _, cx| {
                            t.write(
                                Write::SubmoduleDeinit {
                                    paths: vec![a.clone()],
                                    force: false,
                                },
                                cx,
                            )
                        }))),
                )
                .item(
                    PopupMenuItem::new("Deinitialize, discarding its changes…")
                        .danger()
                        .disabled(!ready)
                        .on_click(act(Box::new(move |t, _, cx| {
                            t.confirm(
                                Confirm {
                                    title: "Deinitialize, discarding its changes",
                                    subject: b.clone(),
                                    says: "Its checkout is taken away, with every change in it that was \
                                           not committed and pushed. There is no undo for this one.",
                                    label: "Discard and deinitialize",
                                    write: Write::SubmoduleDeinit {
                                        paths: vec![b.clone()],
                                        force: true,
                                    },
                                },
                                cx,
                            )
                        }))),
                );
        }
        menu
    }

    /// The menu on the Submodules heading: the same, for all of them at once.
    pub fn submodules_menu(&mut self, menu: PopupMenu, cx: &mut Context<Self>) -> PopupMenu {
        let ready = !self.busy;
        let tab = cx.entity().downgrade();
        let item = |label: &'static str, write: fn(Vec<String>) -> Write| {
            let tab = tab.clone();
            PopupMenuItem::new(label)
                .disabled(!ready)
                .on_click(move |_, _, cx| {
                    if let Some(t) = tab.upgrade() {
                        t.update(cx, |t, cx| t.write(write(Vec::new()), cx));
                    }
                })
        };
        menu.item(item(
            "Clone and update all to the recorded commits",
            Write::SubmoduleUpdate,
        ))
        .item(item(
            "Update all to upstream's latest",
            Write::SubmoduleUpdateRemote,
        ))
        .item(item("Sync all URLs from .gitmodules", Write::SubmoduleSync))
    }

    pub fn stash_buttons(&mut self, stash: &Stash, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.busy;
        let index = stash.index;
        let button = |id: &'static str,
                      label: &'static str,
                      tip: &'static str,
                      write: fn(usize) -> Write,
                      cx: &mut Context<Self>| {
            Button::new(id)
                .cursor_pointer()
                .small()
                .outline()
                .label(label)
                .tooltip(tip)
                .off(busy)
                .on_click(cx.listener(move |t, _, _, cx| t.write(write(index), cx)))
        };
        h_flex()
            .gap(px(space::SP_2))
            .child(button(
                "stash-pop",
                "Pop",
                "Put the work back and forget the stash",
                pop,
                cx,
            ))
            .child(button(
                "stash-apply",
                "Apply",
                "Put the work back and keep the stash",
                apply,
                cx,
            ))
            .child(button(
                "stash-drop",
                "Drop",
                "Throw this away. There is no undo.",
                drop_stash,
                cx,
            ))
            .into_any_element()
    }

    /// Whichever of the action dialogs is open.
    pub fn action_dialogs(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = *cx.palette();
        let busy = self.busy;
        let branch = self.branch_name();
        let note = |s: SharedString| {
            div()
                .text_size(px(text::FS_11))
                .text_color(p.fg_muted)
                .child(s)
        };
        let body = |s: SharedString| {
            div()
                .text_size(px(text::FS_12))
                .text_color(p.fg_secondary)
                .child(s)
        };
        let field = |id: &'static str, input: &Entity<InputState>| {
            div().id(id).test_support().child(Input::new(input))
        };
        let mut out = Vec::new();

        if let Some((name, _, from)) = &self.acts.naming {
            let ready = !name.read(cx).value().trim().is_empty();
            let card = ui::card("New branch")
                .child(
                    div()
                        .font_family(CODE_FONT)
                        .text_size(px(text::FS_11))
                        .text_color(p.fg_muted)
                        .child(SharedString::from(format!("from {from}"))),
                )
                .child(field("branch-name", name))
                .child(buttons(
                    Button::new("branch-create")
                        .cursor_pointer()
                        .primary()
                        .label("Create")
                        .off(!ready)
                        .on_click(cx.listener(|t, _, _, cx| t.answer_branch(true, cx))),
                    cx.listener(|t, _, _, cx| t.answer_branch(false, cx)),
                ));
            out.push(ui::modal(card, &self.dialog_focus, self.dismisser(cx), cx));
        }

        if let Some((target, name, message)) = &self.acts.tagging {
            let ready = !name.read(cx).value().trim().is_empty();
            let annotated = !message.read(cx).value().trim().is_empty();
            let card = ui::card("New tag")
                .child(
                    div()
                        .font_family(CODE_FONT)
                        .text_size(px(text::FS_11))
                        .text_color(p.fg_muted)
                        .child(SharedString::from(format!("on {}", short_hash(target)))),
                )
                .child(field("tag-name", name))
                .child(field("tag-message", message))
                .child(note(if annotated {
                    "An annotated tag, carrying this message, its author and a date.".into()
                } else {
                    "A lightweight tag: a name pointing straight at the commit.".into()
                }))
                .child(buttons(
                    Button::new("tag-create")
                        .cursor_pointer()
                        .primary()
                        .label("Create")
                        .off(!ready)
                        .on_click(cx.listener(|t, _, _, cx| t.answer_tag(true, cx))),
                    cx.listener(|t, _, _, cx| t.answer_tag(false, cx)),
                ));
            out.push(ui::modal(card, &self.dialog_focus, self.dismisser(cx), cx));
        }

        if let Some((id, summary, body_box)) = &self.acts.rewording {
            let id = *id;
            let ready = !summary.read(cx).value().trim().is_empty() && !busy;
            let is_head = self.loaded().is_some_and(|l| l.head.target == Some(id));
            let card = ui::card("Edit message")
                .w(px(460.))
                .child(div().font_family(CODE_FONT).text_size(px(text::FS_11)).text_color(p.fg_muted).child(SharedString::from(format!("of {}", short_hash(&id)))))
                .child(field("reword-summary", summary))
                .child(div().id("reword-body").test_support().child(Textarea::new(body_box)))
                .child(note(if is_head {
                    "Only the message changes: the files, the author and the date stay as they are.".into()
                } else {
                    "Only the message changes. The commits after it are written again on top, with the same contents.".into()
                }))
                .child(note("If it was already pushed, the branch will need a force push.".into()))
                .child(buttons(
                    Button::new("reword-save").cursor_pointer().primary().label("Save").off(!ready).on_click(cx.listener(|t, _, _, cx| t.answer_reword(true, cx))),
                    cx.listener(|t, _, _, cx| t.answer_reword(false, cx)),
                ));
            out.push(ui::modal(card, &self.dialog_focus, self.dismisser(cx), cx));
        }

        if let Some(id) = self.acts.resetting {
            let mode = |id_: &'static str,
                        label: &'static str,
                        how: Reset,
                        says: &'static str,
                        danger: bool,
                        cx: &mut Context<Self>| {
                let b = Button::new(id_)
                    .cursor_pointer()
                    .label(label)
                    .off(busy)
                    .on_click(cx.listener(move |t, _, _, cx| t.answer_reset(Some(how), cx)));
                h_flex()
                    .gap(px(space::SP_5))
                    .child(div().w(px(120.)).flex_none().child(if danger {
                        b.danger()
                    } else {
                        b.outline()
                    }))
                    .child(
                        div()
                            .text_size(px(text::FS_11))
                            .text_color(p.fg_muted)
                            .child(says),
                    )
            };
            let card = ui::card(format!("Reset {branch} to {}", short_hash(&id)))
                .w(px(420.))
                .child(body("Everything committed after this point stops being on the branch. What happens to the changes themselves is the choice:".into()))
                .child(mode("reset-soft", "Keep staged", Reset::Soft, "The changes stay staged, ready to be committed again as one.", false, cx))
                .child(mode("reset-mixed", "Keep unstaged", Reset::Mixed, "The changes stay in the working tree, out of the index.", false, cx))
                .child(mode("reset-hard", "Discard", Reset::Hard, "The changes go. There is no undo for this one.", true, cx))
                .child(h_flex().justify_end().child(Button::new("reset-cancel").cursor_pointer().label("Cancel").on_click(cx.listener(|t, _, _, cx| t.answer_reset(None, cx)))));
            out.push(ui::modal(card, &self.dialog_focus, self.dismisser(cx), cx));
        }

        if let Some((_, label)) = &self.acts.rebasing {
            let card = ui::card(format!("Rebase {branch} onto {label}"))
                .w(px(420.))
                .child(body(format!("The commits on {branch} that {label} does not have are replayed on top of it, one by one, as new commits.").into()))
                .child(note("If they were already pushed, the branch will need a force push.".into()))
                .child(buttons(
                    Button::new("rebase-confirm").cursor_pointer().primary().label("Rebase").off(busy).on_click(cx.listener(|t, _, _, cx| t.answer_rebase(true, cx))),
                    cx.listener(|t, _, _, cx| t.answer_rebase(false, cx)),
                ));
            out.push(ui::modal(card, &self.dialog_focus, self.dismisser(cx), cx));
        }

        if let Some(confirm) = &self.acts.confirming {
            let card = ui::card(confirm.title)
                .w(px(400.))
                .child(
                    div()
                        .font_family(CODE_FONT)
                        .text_size(px(text::FS_12))
                        .text_color(p.fg_muted)
                        .child(SharedString::from(confirm.subject.clone())),
                )
                .child(body(confirm.says.into()))
                .child(buttons(
                    Button::new("confirm-yes")
                        .cursor_pointer()
                        .danger()
                        .label(confirm.label)
                        .off(busy)
                        .on_click(cx.listener(|t, _, _, cx| t.answer_confirm(true, cx))),
                    cx.listener(|t, _, _, cx| t.answer_confirm(false, cx)),
                ));
            out.push(ui::modal(card, &self.dialog_focus, self.dismisser(cx), cx));
        }

        if let Some(edit) = &self.acts.remote {
            let ready = self.remote_write(cx).is_some();
            let (title, subtitle, fields, confirm): (&str, Option<String>, Vec<AnyElement>, Button) = match edit {
                RemoteEdit::Add { name, url } => (
                    "Add a remote",
                    None,
                    vec![field("remote-name", name).into_any_element(), field("remote-url", url).into_any_element()],
                    Button::new("remote-confirm").cursor_pointer().primary().label("Add"),
                ),
                RemoteEdit::Url { remote, url } => (
                    "Change the URL",
                    Some(format!("of {remote}")),
                    vec![field("remote-url", url).into_any_element()],
                    Button::new("remote-confirm").cursor_pointer().primary().label("Change"),
                ),
                RemoteEdit::Rename { remote, to } => (
                    "Rename a remote",
                    Some(format!("{remote} becomes")),
                    vec![field("remote-name", to).into_any_element()],
                    Button::new("remote-confirm").cursor_pointer().primary().label("Rename"),
                ),
                RemoteEdit::Remove { remote } => (
                    "Remove a remote",
                    Some(remote.clone()),
                    vec![body("The remote and its remote-tracking branches go. Nothing is pushed, and nothing on the server is touched.".into()).into_any_element()],
                    Button::new("remote-confirm").cursor_pointer().danger().label("Remove"),
                ),
            };
            let card = ui::card(title)
                .w(px(380.))
                .children(subtitle.map(|s| {
                    div()
                        .font_family(CODE_FONT)
                        .text_size(px(text::FS_12))
                        .text_color(p.fg_muted)
                        .child(SharedString::from(s))
                }))
                .children(fields)
                .child(buttons(
                    confirm
                        .off(!ready)
                        .on_click(cx.listener(|t, _, _, cx| t.answer_remote(true, cx))),
                    cx.listener(|t, _, _, cx| t.answer_remote(false, cx)),
                ));
            out.push(ui::modal(card, &self.dialog_focus, self.dismisser(cx), cx));
        }
        out
    }
}

/// A dialog's buttons: what it does, and Cancel.
fn buttons(confirm: Button, cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    h_flex()
        .justify_end()
        .gap(px(space::SP_4))
        .child(
            Button::new("dialog-cancel")
                .cursor_pointer()
                .label("Cancel")
                .on_click(cancel),
        )
        .child(confirm)
}

/// The three things a stash can have done to it, by its index: a `Write`
/// is not `Clone`, so each click makes its own.
fn pop(index: usize) -> Write {
    Write::StashApply { index, pop: true }
}

fn apply(index: usize) -> Write {
    Write::StashApply { index, pop: false }
}

impl Tab {
    /// The stashes, each with what can be done to it: Ctrl+S.
    pub fn show_stash_list(&mut self, cx: &mut Context<Self>) {
        self.acts.stashes = true;
        self.focus_dialog = true;
        cx.notify();
    }

    pub fn stash_list_dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.acts.stashes {
            return None;
        }
        let p = *cx.palette();
        let busy = self.busy;
        let rows: Vec<AnyElement> = self
            .stashes
            .iter()
            .map(|stash| {
                let index = stash.index;
                let button = |id: &str,
                              label: &'static str,
                              tip: &'static str,
                              write: fn(usize) -> Write| {
                    Button::new(SharedString::from(format!("{id}-{index}")))
                        .cursor_pointer()
                        .small()
                        .ghost()
                        .label(label)
                        .tooltip(tip)
                        .off(busy)
                        .on_click(cx.listener(move |t, _, _, cx| {
                            // Applying or dropping renumbers everything below
                            // it: the list on screen is out of date at once.
                            t.acts.stashes = false;
                            t.write(write(index), cx);
                        }))
                };
                h_flex()
                    .gap(px(space::SP_3))
                    .py(px(space::SP_2))
                    .text_size(px(text::FS_12))
                    .child(
                        div()
                            .flex_none()
                            .font_family(CODE_FONT)
                            .text_size(px(text::FS_11))
                            .text_color(p.fg_muted)
                            .child(SharedString::from(format!("stash@{{{index}}}"))),
                    )
                    .children(stash.branch.clone().map(|b| {
                        div()
                            .flex_none()
                            .font_family(CODE_FONT)
                            .text_size(px(text::FS_11))
                            .text_color(p.accent)
                            .child(SharedString::from(b))
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(stash.message.clone())),
                    )
                    .child(button(
                        "list-pop",
                        "Pop",
                        "Put the work back and forget the stash",
                        pop,
                    ))
                    .child(button(
                        "list-apply",
                        "Apply",
                        "Put the work back and keep the stash",
                        apply,
                    ))
                    .child(button(
                        "list-drop",
                        "Drop",
                        "Throw this away. There is no undo.",
                        drop_stash,
                    ))
                    .into_any_element()
            })
            .collect();
        let empty = rows.is_empty();
        let card = ui::card("Stashes")
            .w(px(520.))
            .children(rows)
            .when(empty, |c| {
                c.child(
                    div()
                        .text_size(px(text::FS_12))
                        .text_color(p.fg_muted)
                        .child("Nothing is put away."),
                )
            })
            .child(
                h_flex().justify_end().child(
                    Button::new("stash-list-close")
                        .cursor_pointer()
                        .label("Close")
                        .on_click(cx.listener(|t, _, _, cx| {
                            t.acts.stashes = false;
                            cx.notify();
                        })),
                ),
            );
        Some(ui::modal(card, &self.dialog_focus, self.dismisser(cx), cx))
    }
}

fn drop_stash(index: usize) -> Write {
    Write::StashDrop { index }
}

#[cfg(test)]
#[path = "actions_tests.rs"]
mod tests;

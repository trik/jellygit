//! One open repository: its worker, and what the worker has said so far.
//!
//! The worker is `jg_app`'s, unchanged. What differs from the egui app is how
//! its replies are noticed. egui redraws every frame and drains them as it
//! goes; GPUI draws only when told something changed, so the worker's wake-up
//! is a message on a channel that a task on the UI thread waits on, and each
//! one drains whatever has arrived and redraws once.

use std::path::{Path, PathBuf};

use futures::StreamExt as _;
use gpui_kit::{Context, EventEmitter, SharedString, Task};
use jg_app::settings::Settings;
use jg_app::worker::{Loaded, Reply, Request, Worker};

/// Where a tab is in opening its repository.
pub enum State {
    /// Nothing asked for: the welcome screen.
    Empty,
    Opening,
    Open(Box<Loaded>),
    /// The folder is not inside a repository; the path is the one asked for.
    NotARepository(PathBuf),
    Failed(SharedString),
}

pub struct Tab {
    /// What the tab is on: asked for until the worker says where the
    /// repository actually is, which is often a directory or two above.
    pub path: Option<PathBuf>,
    pub state: State,
    worker: Worker,
    /// Waits on the worker's wake-ups for as long as the tab lives.
    _replies: Task<()>,
}

/// What the app needs to hear about from a tab, beyond redrawing it.
pub enum Event {
    /// A repository opened, at this root.
    Opened(PathBuf),
}

impl EventEmitter<Event> for Tab {}

impl Tab {
    pub fn new(path: Option<PathBuf>, settings: &Settings, cx: &mut Context<Self>) -> Self {
        let (wake, mut woken) = futures::channel::mpsc::unbounded::<()>();
        let worker = Worker::spawn(move || {
            let _ = wake.unbounded_send(());
        });
        worker.send(Request::Options(settings.options));
        worker.send(Request::HistoryLimit(settings.history_limit));

        let replies = cx.spawn(async move |this, cx| {
            while woken.next().await.is_some() {
                // A burst of wake-ups is one redraw: the replies behind all of
                // them are drained by the first.
                while woken.try_recv().is_ok() {}
                if this.update(cx, |tab, cx| tab.take_replies(cx)).is_err() {
                    break;
                }
            }
        });

        let state = match &path {
            Some(path) => {
                worker.send(Request::Open(path.clone()));
                State::Opening
            }
            None => State::Empty,
        };

        Self {
            path,
            state,
            worker,
            _replies: replies,
        }
    }

    /// Open `path` in this tab, in place of whatever it had.
    pub fn open(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.path = Some(path.to_path_buf());
        self.state = State::Opening;
        self.worker.send(Request::Open(path.to_path_buf()));
        cx.notify();
    }

    /// The name the tab bar shows: the repository's folder.
    pub fn title(&self) -> SharedString {
        match &self.path {
            Some(path) => path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string())
                .into(),
            None => "New tab".into(),
        }
    }

    fn take_replies(&mut self, cx: &mut Context<Self>) {
        let replies: Vec<Reply> = self.worker.drain().collect();
        for reply in replies {
            match reply {
                Reply::Opened(loaded) => {
                    // The root git found, not the folder that was picked.
                    self.path = Some(loaded.path.clone());
                    cx.emit(Event::Opened(loaded.path.clone()));
                    self.state = State::Open(loaded);
                }
                Reply::NotARepository(at) => self.state = State::NotARepository(at),
                Reply::Failed(message) => {
                    // A failure while open is about one action, not the
                    // repository: it gets shown with the action, later.
                    if !matches!(self.state, State::Open(_)) {
                        self.state = State::Failed(message.into());
                    }
                }
                _ => {}
            }
        }
        cx.notify();
    }
}

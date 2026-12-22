//! A clone's second half: its submodules.
//!
//! A binary of its own, with the one test in it, because the submodules are
//! cloned over the file transport, which modern git refuses unless told —
//! and a submodule's clone is a git process of its own, that reads no config
//! of the superproject's. The environment is the one way to tell it, and
//! changing that is only sound where no other test runs alongside.

mod support;

use std::sync::atomic::AtomicBool;

use jg_git::{clone, clone_submodules};
use support::Fixture;

#[test]
fn a_clone_brings_its_submodules_down_after_it() {
    // SAFETY: the only test in this binary, set before it starts anything.
    unsafe {
        std::env::set_var("GIT_CONFIG_COUNT", "1");
        std::env::set_var("GIT_CONFIG_KEY_0", "protocol.file.allow");
        std::env::set_var("GIT_CONFIG_VALUE_0", "always");
    }
    let upstream = Fixture::empty();
    upstream.commit("lib one");
    let app = Fixture::empty();
    app.commit("app one");
    app.git(&[
        "submodule",
        "add",
        "--quiet",
        upstream.path().to_str().expect("a utf-8 fixture path"),
        "vendor/lib",
    ]);
    app.git(&["commit", "--quiet", "-m", "add the submodule"]);
    let bare = app.add_remote("origin");
    app.repo().push("origin", "main", true).expect("push");

    let into = tempfile::tempdir().expect("temp dir");
    let into = into.path().join("cloned");
    let never = AtomicBool::new(false);
    clone(
        &format!("file://{}", bare.path().display()),
        &into,
        |_| {},
        &never,
    )
    .expect("clone");
    assert!(!into.join("vendor/lib/lib one.txt").exists(), "not yet");

    clone_submodules(&into, |_| {}, &never).expect("submodules");

    assert!(into.join("vendor/lib/lib one.txt").exists());
}

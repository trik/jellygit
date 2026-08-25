//! Times the cold read path against a real repository.
//!
//! This is the number the whole project is judged on: how long after a click
//! before a graph is on screen. Run it with
//!
//! ```sh
//! cargo run --release --example walk -- /path/to/repo
//! ```
//!
//! The two halves are timed apart because the app treats them apart. Only the
//! first — the walk, the first chunk of text, and the layout — happens before
//! the window can draw. Reading the rest of the messages is the second, and it
//! happens on the worker while the app is already usable, so it costs
//! throughput rather than latency.

use std::time::Instant;

/// Matches `worker::CHUNK`: what the app decodes before it draws anything.
const CHUNK: usize = 2_000;

fn main() {
    let path = std::env::args_os()
        .nth(1)
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().expect("a working directory"));
    let limit: usize = std::env::args()
        .nth(2)
        .and_then(|n| n.parse().ok())
        .unwrap_or(usize::MAX);

    let start = Instant::now();
    let repo = jg_git::Repo::open(&path).expect("open the repository");
    let opened = start.elapsed();

    let mark = Instant::now();
    let refs = repo.refs().expect("read refs");
    let refs_took = mark.elapsed();

    let mark = Instant::now();
    let commits = repo.walk(limit, jg_git::Scope::All).expect("walk history");
    let walked = mark.elapsed();
    let ids: Vec<jg_git::ObjectId> = commits.iter().map(|c| c.id).collect();

    let mark = Instant::now();
    repo.details(&ids[..ids.len().min(CHUNK)])
        .expect("read the first chunk");
    let first_chunk = mark.elapsed();

    let mark = Instant::now();
    let layout = jg_graph::layout(&commits, |c| c.id, |c| c.parents.as_slice());
    let laid_out = mark.elapsed();

    let on_screen = start.elapsed();

    // What the worker goes on doing afterwards, with the window already up.
    let mark = Instant::now();
    for chunk in ids[ids.len().min(CHUNK)..].chunks(CHUNK) {
        repo.details(chunk).expect("read a chunk");
    }
    let filled = mark.elapsed();

    println!("{}", path.display());
    println!(
        "  {:>10} refs         {refs:>8?}",
        format!("{:?}", refs_took),
        refs = refs.len()
    );
    println!(
        "  {:>10} walk         {:>8}",
        format!("{:?}", walked),
        commits.len()
    );
    println!(
        "  {:>10} first chunk  {:>8}",
        format!("{:?}", first_chunk),
        ids.len().min(CHUNK)
    );
    println!(
        "  {:>10} layout       {:>8} lanes",
        format!("{:?}", laid_out),
        layout.lane_count
    );
    println!("  {:>10} open", format!("{:?}", opened));
    println!("  {:>10} ON SCREEN", format!("{:?}", on_screen));
    println!(
        "\n  {:>10} the rest, in the background  {:>8}",
        format!("{:?}", filled),
        ids.len().saturating_sub(CHUNK)
    );

    let merges = commits.iter().filter(|c| c.parents.len() > 1).count();
    println!(
        "\n  {merges} merges, {:.0} commits/s walked",
        commits.len() as f64 / walked.as_secs_f64()
    );
}

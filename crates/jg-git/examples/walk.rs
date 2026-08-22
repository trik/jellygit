//! Times the cold read path against a real repository.
//!
//! This is the number the whole project is judged on: how long after a click
//! before a graph is on screen. Run it with
//!
//! ```sh
//! cargo run --release --example walk -- /path/to/repo
//! ```

use std::time::Instant;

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
    let commits = repo
        .history(limit, jg_git::Scope::All)
        .expect("walk history");
    let walked = mark.elapsed();

    let mark = Instant::now();
    let layout = jg_graph::layout(&commits, |c| c.id, |c| c.parents.as_slice());
    let laid_out = mark.elapsed();

    let total = start.elapsed();

    println!("{}", path.display());
    println!(
        "  {:>10} refs      {refs:>7?}",
        format!("{:?}", refs_took),
        refs = refs.len()
    );
    println!(
        "  {:>10} commits   {:>7}",
        format!("{:?}", walked),
        commits.len()
    );
    println!(
        "  {:>10} layout    {:>7} lanes",
        format!("{:?}", laid_out),
        layout.lane_count
    );
    println!("  {:>10} open", format!("{:?}", opened));
    println!("  {:>10} TOTAL", format!("{:?}", total));

    let merges = commits.iter().filter(|c| c.parents.len() > 1).count();
    println!(
        "\n  {merges} merges, {} commits/s",
        commits.len() as f64 / walked.as_secs_f64()
    );
}

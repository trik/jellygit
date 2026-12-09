//! How commits are put into words: ages, dates, short hashes, initials, and
//! which colour an author is. Shared by both front ends, so a commit reads the
//! same in either.

use std::path::PathBuf;

use jg_git::ObjectId;

/// `YYYY-MM-DD HH:MM`, in UTC.
///
/// Written out rather than pulled in from a date library: this is the only
/// formatting the app does, and the civil-from-days conversion is small enough
/// to be worth a dependency less.
pub fn format_date(seconds: i64) -> String {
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
pub fn format_age(seconds: i64, now: i64) -> String {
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
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Abbreviated object id, at git's default length.
pub fn short_hash(id: &ObjectId) -> String {
    id.to_string()[..7].to_owned()
}

/// Initials for an author, as the design system's `Avatar` derives them: the
/// first letter of the first two words.
pub fn initials(name: &str) -> String {
    name.split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .collect()
}

/// Which lane colour an author gets, from the design system's own hash — so the
/// same person is the same colour in every list, without storing anything.
pub fn author_lane(name: &str) -> u16 {
    let mut h: u32 = 0;
    for byte in name.bytes() {
        h = h.wrapping_mul(31).wrapping_add(byte as u32);
    }
    (h % 8) as u16
}

/// `31900` as `31,900`. The design system shows the count grouped, and a clone
/// deals in numbers long enough for that to be the difference between reading
/// it and counting digits.
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Expand a leading `~`, which is the shell's job and not the file dialog's —
/// but the path box is typed into, and `~/code/thing` is what people type.
pub fn expand(path: &str) -> PathBuf {
    under(path, std::env::var_os("HOME").map(PathBuf::from))
}

/// `expand`, with the home directory passed in rather than read, so that it can
/// be tested without setting an environment variable the whole test binary
/// shares.
pub fn under(path: &str, home: Option<PathBuf>) -> PathBuf {
    let path = path.trim();
    match (path.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    }
}

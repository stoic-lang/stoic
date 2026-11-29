//! Claims with fencing tokens (docs/design/ENFORCEMENT.md P3): an agent
//! claims a segment of `stoic.segments` on the `stoic-claims` branch, each
//! claim gets a token that only rises, `stoic lock --as` stamps the token
//! it relocked under into the lock's `fences`, and `stoic verify --against`
//! reports a change whose claim was taken over (STALE) or that no claim
//! fences (SCOPE).
//!
//! The branch's tree is `claims/SEGMENT.json` per claimed segment, plus
//! `seq`, the last token issued. Every change is one commit whose parent is
//! the tip it read, stored by compare-and-swap of the ref (`git update-ref
//! REF NEW OLD`), so of two changes at once only one lands; worktrees of one
//! repository share the ref. Expiry only lets another agent take a claim
//! over; nothing uses a clock to decide what verifies
//! (docs/research/02-parallel-agents-and-locking.md §4).

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

/// The branch claims live on.
pub const BRANCH: &str = "stoic-claims";
/// Its local ref, which claims are written to.
const LOCAL: &str = "refs/heads/stoic-claims";
/// Where a CI checkout has it: read when the local branch doesn't exist.
const ORIGIN: &str = "refs/remotes/origin/stoic-claims";

/// One segment's claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claim {
    pub segment: String,
    pub holder: String,
    pub token: u64,
    /// UTC, `YYYY-MM-DDTHH:MM:SSZ`.
    pub claimed: String,
    /// When another agent may take it over; never when it stops counting.
    pub expires: String,
}

impl Claim {
    /// Whether it may be taken over at `now` (seconds since the epoch). A
    /// time that can't be read counts as expired: it only allows a takeover.
    pub fn expired(&self, now: u64) -> bool {
        parse_time(&self.expires).is_none_or(|e| now >= e)
    }
}

/// What a lock records of who last changed a segment in a relock: the
/// claim it was relocked under, or with no token its owner in
/// `stoic.segments`, relocking without a claim (an owner's fence).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<u64>,
    pub holder: String,
}

impl Fence {
    /// The fence of a relock under claim `c`.
    pub fn of(c: &Claim) -> Fence {
        Fence {
            token: Some(c.token),
            holder: c.holder.clone(),
        }
    }

    /// The fence of a relock by `owner`, without a claim.
    pub fn owner(owner: &str) -> Fence {
        Fence {
            token: None,
            holder: owner.to_string(),
        }
    }
}

/// What the branch holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Board {
    /// By segment.
    pub claims: BTreeMap<String, Claim>,
    /// The last token issued.
    pub seq: u64,
}

/// The branch as read: its board, the commit it was read from, and the
/// ref that names that commit.
struct Read {
    board: Board,
    tip: Option<String>,
    /// The local branch's tip, the old value of the compare-and-swap
    /// (`None`: the local branch doesn't exist yet).
    local: Option<String>,
}

/// Seconds since the epoch.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `secs` as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn format_time(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rest = secs % 86_400;
    let (y, m, d) = civil(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

/// `YYYY-MM-DDTHH:MM:SSZ` as seconds since the epoch.
pub fn parse_time(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() != 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[19] != b'Z' {
        return None;
    }
    let n = |from: usize, to: usize| s.get(from..to)?.parse::<u64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let (hh, mm, ss) = (n(11, 13)?, n(14, 16)?, n(17, 19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    let days = days_from_civil(y as i64, m as u32, d as u32);
    u64::try_from(days)
        .ok()
        .map(|days| days * 86_400 + hh * 3600 + mm * 60 + ss)
}

/// The civil date of a day count since 1970-01-01 (Howard Hinnant's
/// algorithm).
fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe as i64 + era * 400;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The day count since 1970-01-01 of a civil date.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = u64::from(if m > 2 { m - 3 } else { m + 9 });
    let doy = (153 * mp + 2) / 5 + u64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// The longest claim: 100 years. Its expiry is then always a time
/// [`format_time`] writes and [`parse_time`] reads back (a claim whose
/// expiry can't be read counts as expired), and never overflows.
pub const MAX_TTL: u64 = 36_500 * 86_400;

/// `2h`, `30m`, `90s`, `1d` in seconds, at most [`MAX_TTL`].
pub fn parse_duration(s: &str) -> Option<u64> {
    let unit = match s.chars().last()? {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        'd' => 86_400,
        _ => return None,
    };
    let digits = &s[..s.len() - 1];
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    digits
        .parse::<u64>()
        .ok()?
        .checked_mul(unit)
        .filter(|&secs| secs <= MAX_TTL)
}

/// The folder of the lock at `lock_path`, for running git in.
pub fn lock_dir(lock_path: &Path) -> PathBuf {
    match lock_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(dir) => dir.to_path_buf(),
        None => PathBuf::from("."),
    }
}

/// Whether `dir` is in a git work tree.
pub fn in_git(dir: &Path) -> bool {
    inside(git(dir, &IS_INSIDE, None))
}

const IS_INSIDE: [&str; 2] = ["rev-parse", "--is-inside-work-tree"];

/// What `git rev-parse --is-inside-work-tree` said: whether it's a work tree.
fn inside(said: Result<String, String>) -> bool {
    said.is_ok_and(|s| s.trim() == "true")
}

/// The arguments asking git for the commit `r` names.
fn tip_args(r: &str) -> Vec<String> {
    vec![
        "rev-parse".into(),
        "--verify".into(),
        "--quiet".into(),
        format!("{r}^{{commit}}"),
    ]
}

/// The commit a [`tip_args`] run said, if any.
fn tip(said: Result<String, String>) -> Option<String> {
    said.ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The claims of the repository holding `dir`: `Ok(None)` outside git or
/// when there is no claims branch (neither the local one nor origin's).
pub fn read(dir: &Path) -> Result<Option<Board>, String> {
    // Three questions none depends on, asked at once: three git runs then
    // take about one's time. Origin's tip counts only without a local one.
    let [is_inside, local, origin] = answers(git_all(
        dir,
        [
            IS_INSIDE.map(String::from).to_vec(),
            tip_args(LOCAL),
            tip_args(ORIGIN),
        ],
    ));
    if !inside(is_inside) {
        return Ok(None);
    }
    let r = read_at(dir, tip(local), tip(origin))?;
    Ok(r.tip.is_some().then_some(r.board))
}

fn read_tip(dir: &Path) -> Result<Read, String> {
    let [local, origin] = answers(git_all(dir, [tip_args(LOCAL), tip_args(ORIGIN)]));
    read_at(dir, tip(local), tip(origin))
}

/// The results of a [`git_all`] of `N` runs, as an array.
fn answers<const N: usize>(all: Vec<Result<String, String>>) -> [Result<String, String>; N] {
    all.try_into().expect("one answer per run")
}

/// The branch as read from its local tip, or without one from origin's.
fn read_at(dir: &Path, local: Option<String>, origin: Option<String>) -> Result<Read, String> {
    let tip = local.clone().or(origin);
    let Some(commit) = &tip else {
        return Ok(Read {
            board: Board::default(),
            tip: None,
            local,
        });
    };
    let bad = |what: &str, e: &str| {
        format!(
            "{BRANCH} at {}: {what}: {e}",
            &commit[..8.min(commit.len())]
        )
    };
    // `--full-tree`: run in a subfolder (a lock in spec/), ls-tree would
    // list only the entries under that folder's path, which is none.
    let [seq, names] = answers(git_all(
        dir,
        [
            vec!["show".into(), format!("{commit}:seq")],
            vec![
                "ls-tree".into(),
                "--full-tree".into(),
                "--name-only".into(),
                format!("{commit}:claims"),
            ],
        ],
    ));
    let seq = match seq {
        Ok(s) => s
            .trim()
            .parse::<u64>()
            .map_err(|e| bad("seq isn't a number", &e.to_string()))?,
        Err(_) => 0,
    };
    let names = names.unwrap_or_default();
    let names: Vec<&str> = names.lines().filter(|n| n.ends_with(".json")).collect();
    let texts = git_all(
        dir,
        names
            .iter()
            .map(|name| vec!["show".into(), format!("{commit}:claims/{name}")]),
    );
    let mut claims = BTreeMap::new();
    for (name, text) in names.iter().zip(texts) {
        let text = text.map_err(|e| bad(&format!("claims/{name}"), &e))?;
        let c: Claim = serde_json::from_str(&text)
            .map_err(|e| bad(&format!("claims/{name} isn't a claim"), &e.to_string()))?;
        claims.insert(c.segment.clone(), c);
    }
    Ok(Read {
        board: Board { claims, seq },
        tip,
        local,
    })
}

/// Why [`change`] stored nothing.
#[derive(Debug)]
pub enum Failed<E> {
    /// What the caller's function refused.
    Refused(E),
    /// Another change landed between reading and storing, twice.
    Raced,
    /// Git failed.
    Git(String),
}

/// Change the claims of the repository holding `dir`: `make` gets the board
/// as read and returns the new one, a commit message and what to give
/// back. The new board is stored as one commit on the branch, by
/// compare-and-swap of its ref; when another change landed meanwhile, the
/// branch is read again and `make` runs again, once. `agent` is the
/// commit's author.
pub fn change<T, E>(
    dir: &Path,
    agent: &str,
    mut make: impl FnMut(&Board) -> Result<(Board, String, T), E>,
) -> Result<T, Failed<E>> {
    for _ in 0..2 {
        let read = read_tip(dir).map_err(Failed::Git)?;
        let (board, message, out) = make(&read.board).map_err(Failed::Refused)?;
        let commit =
            store(dir, agent, &board, &message, read.tip.as_deref()).map_err(Failed::Git)?;
        let old = read.local.unwrap_or_default();
        if git(
            dir,
            &["update-ref", "-m", &message, LOCAL, &commit, &old],
            None,
        )
        .is_ok()
        {
            return Ok(out);
        }
    }
    Err(Failed::Raced)
}

/// Write `board` as a commit whose parent is `parent`; its hash.
fn store(
    dir: &Path,
    agent: &str,
    board: &Board,
    message: &str,
    parent: Option<&str>,
) -> Result<String, String> {
    let blob = |text: &str| git(dir, &["hash-object", "-w", "--stdin"], Some(text));
    let mut root = String::new();
    if !board.claims.is_empty() {
        let mut entries = String::new();
        for (seg, c) in &board.claims {
            let text = serde_json::to_string_pretty(c).expect("json") + "\n";
            entries.push_str(&format!(
                "100644 blob {}\t{seg}.json\n",
                blob(&text)?.trim()
            ));
        }
        let tree = git(dir, &["mktree"], Some(&entries))?;
        root.push_str(&format!("040000 tree {}\tclaims\n", tree.trim()));
    }
    root.push_str(&format!(
        "100644 blob {}\tseq\n",
        blob(&format!("{}\n", board.seq))?.trim()
    ));
    let tree = git(dir, &["mktree"], Some(&root))?;
    let mut args = vec!["commit-tree", "--no-gpg-sign", tree.trim(), "-m", message];
    if let Some(p) = parent {
        args.extend(["-p", p]);
    }
    // The claims branch is a machine record: its author is the agent.
    let email = format!("{agent}@stoic-claims.invalid");
    let commit = |git: &std::ffi::OsStr| {
        let mut c = Command::new(git);
        c.arg("-C")
            .arg(dir)
            .args(&args)
            .env("GIT_AUTHOR_NAME", agent)
            .env("GIT_AUTHOR_EMAIL", &email)
            .env("GIT_COMMITTER_NAME", agent)
            .env("GIT_COMMITTER_EMAIL", &email)
            .stdin(Stdio::null());
        c
    };
    let out = crate::program::run("git", commit, Command::output)
        .map_err(|e| format!("can't run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Run git in `dir`, with `input` on its stdin; `Ok` is stdout, `Err` the
/// trimmed stderr.
fn git(dir: &Path, args: &[&str], input: Option<&str>) -> Result<String, String> {
    let mut child = spawn(dir, args, input.is_some())?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| format!("writing to git: {e}"))?;
    }
    finish(child)
}

/// Git started in `dir` with `args`, its output piped (and its input,
/// with `input`).
fn spawn<S: AsRef<std::ffi::OsStr>>(
    dir: &Path,
    args: &[S],
    input: bool,
) -> Result<std::process::Child, String> {
    let git = |git: &std::ffi::OsStr| {
        let mut c = Command::new(git);
        c.arg("-C")
            .arg(dir)
            .args(args)
            .stdin(if input { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    };
    crate::program::run("git", git, Command::spawn).map_err(|e| format!("can't run git: {e}"))
}

/// What a [`spawn`]ed git said, as [`git`] gives it.
fn finish(child: std::process::Child) -> Result<String, String> {
    let out = child
        .wait_with_output()
        .map_err(|e| format!("running git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// [`git`] in `dir` with each of `calls` (no input), up to [`AT_ONCE`]
/// running at once: each is started before any is waited for, which takes
/// about one run's time instead of their sum. Their results, in order.
/// Each sees what it would alone: none of them writes.
fn git_all(
    dir: &Path,
    calls: impl IntoIterator<Item = Vec<String>>,
) -> Vec<Result<String, String>> {
    let calls: Vec<Vec<String>> = calls.into_iter().collect();
    let mut out = Vec::with_capacity(calls.len());
    for batch in calls.chunks(AT_ONCE) {
        // Waited for in order: each wait drains only its own run's pipes,
        // so a run that fills one just waits until its turn.
        let started: Vec<_> = batch.iter().map(|a| spawn(dir, a, false)).collect();
        out.extend(started.into_iter().map(|c| c.and_then(finish)));
    }
    out
}

/// How many git runs [`git_all`] keeps going at once (each holds two
/// pipes open).
const AT_ONCE: usize = 16;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_round_trip() {
        for secs in [0, 951_782_400, 1_795_854_723, 4_102_444_799] {
            assert_eq!(parse_time(&format_time(secs)), Some(secs));
        }
        assert_eq!(format_time(1_795_854_723), "2026-11-28T08:32:03Z");
        assert_eq!(format_time(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(parse_time("2026-13-01T00:00:00Z"), None);
        assert_eq!(parse_time("2026-11-28 08:32:03Z"), None);
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("2h"), Some(7200));
        assert_eq!(parse_duration("0s"), Some(0));
        assert_eq!(parse_duration("1d"), Some(86_400));
        assert_eq!(parse_duration("36500d"), Some(MAX_TTL));
        for bad in [
            "2",
            "h",
            "-1h",
            "2w",
            "1.5h",
            "",
            "36501d",
            "213503982334601d",
        ] {
            assert_eq!(parse_duration(bad), None, "{bad}");
        }
    }
}

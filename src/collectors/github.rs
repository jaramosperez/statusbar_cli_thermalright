//! GitHub contribution calendar of the signed-in `gh` user, for the dashboard.
//! The `gh` token is never read or stored here: `gh` makes the request itself.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use serde_json::Value;

pub use crate::models::GithubActivity;

pub type GithubFetch = Box<dyn FnMut() -> Result<Value, String> + Send>;
pub type GithubPoll = Box<dyn FnMut() -> Option<GithubActivity> + Send>;

pub const REFRESH: Duration = Duration::from_secs(30 * 60);
pub const RETRY: Duration = Duration::from_secs(5 * 60);
const GH_TIMEOUT: Duration = Duration::from_secs(10);
/// Without a successful refresh for this long (logged out, offline), the block goes away.
pub const EXPIRE: Duration = Duration::from_secs(24 * 3600);

const QUERY: &str = "query { viewer { contributionsCollection { contributionCalendar { \
    totalContributions weeks { contributionDays { contributionCount contributionLevel date } } } } } }";

fn level(v: &Value) -> u8 {
    match v.as_str() {
        Some("FIRST_QUARTILE") => 1,
        Some("SECOND_QUARTILE") => 2,
        Some("THIRD_QUARTILE") => 3,
        Some("FOURTH_QUARTILE") => 4,
        _ => 0,
    }
}

/// Days in a row with contributions, ending today, or yesterday if today has none yet.
pub fn streak(counts: &[u32]) -> u32 {
    let mut days = counts.iter().rev().peekable();
    if days.peek() == Some(&&0) {
        days.next();
    }
    days.take_while(|&&c| c > 0).count() as u32
}

/// Today's count and the streak as of the local date `today`: the calendar may still end
/// yesterday (refreshed every 30 min, possibly in another time zone).
pub fn today_and_streak(g: &GithubActivity, today: NaiveDate) -> (u32, u32) {
    if g.last_date >= today {
        (g.today, g.streak_days)
    } else if g.last_date.succ_opt() == Some(today) {
        (0, if g.today > 0 { g.streak_days } else { 0 })
    } else {
        (0, 0)
    }
}

pub fn parse_calendar(v: &Value) -> Option<GithubActivity> {
    let cal = &v["data"]["viewer"]["contributionsCollection"]["contributionCalendar"];
    let mut counts = Vec::new();
    let mut levels = Vec::new();
    let mut last_date = None;
    for week in cal["weeks"].as_array()? {
        for d in week["contributionDays"].as_array()? {
            counts.push(d["contributionCount"].as_u64()? as u32);
            levels.push(level(&d["contributionLevel"]));
            last_date = Some(NaiveDate::parse_from_str(d["date"].as_str()?, "%Y-%m-%d").ok()?);
        }
    }
    Some(GithubActivity {
        total: cal["totalContributions"].as_u64()? as u32,
        today: *counts.last()?,
        streak_days: streak(&counts),
        levels,
        last_date: last_date?,
    })
}

/// `gh api graphql`, without a console window, killed after `GH_TIMEOUT`.
fn gh_fetch() -> Result<Value, String> {
    if crate::os::shutting_down() {
        return Err("Windows is shutting down".into());
    }
    let mut cmd = Command::new("gh");
    cmd.args(["api", "graphql", "-f", &format!("query={QUERY}")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| format!("gh not available: {e}"))?;
    let mut stdout = child.stdout.take().ok_or("no gh stdout")?;
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        out
    });
    let deadline = Instant::now() + GH_TIMEOUT;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("gh timed out".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let out = reader.join().map_err(|_| "gh reader panicked")?;
    if !status.success() {
        return Err(format!("gh exited with {status}"));
    }
    serde_json::from_slice(&out).map_err(|e| e.to_string())
}

pub struct GithubCollector {
    fetch: GithubFetch,
    last: Option<GithubActivity>,
    last_ok: Option<Instant>,
    next_at: Option<Instant>,
    last_error: Option<String>,
}

impl Default for GithubCollector {
    fn default() -> Self {
        Self::new(Box::new(gh_fetch))
    }
}

impl GithubCollector {
    pub fn new(fetch: GithubFetch) -> Self {
        Self {
            fetch,
            last: None,
            last_ok: None,
            next_at: None,
            last_error: None,
        }
    }

    /// Cached calendar; refreshed every 30 min, 5 min after an error, dropped after a day
    /// without a successful refresh.
    pub fn poll(&mut self, now: Instant) -> Option<GithubActivity> {
        if self.next_at.is_none_or(|t| now >= t) {
            let result = (self.fetch)().and_then(|v| {
                parse_calendar(&v).ok_or_else(|| "unexpected GitHub response".to_string())
            });
            match result {
                Ok(activity) => {
                    self.last = Some(activity);
                    self.last_ok = Some(now);
                    self.last_error = None;
                    self.next_at = Some(now + REFRESH);
                }
                Err(e) => {
                    if self.last_error.as_ref() != Some(&e) {
                        log::debug!("github calendar failed: {e}");
                        self.last_error = Some(e);
                    }
                    self.next_at = Some(now + RETRY);
                    if self.last_ok.is_none_or(|t| now.duration_since(t) > EXPIRE) {
                        self.last = None;
                    }
                }
            }
        }
        self.last.clone()
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn gh_is_not_started_while_windows_shuts_down() {
        let _guard = crate::os::simulate_shutdown();
        let err = gh_fetch().unwrap_err();
        assert!(err.contains("shutting down"), "{err}");
    }
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    fn day(count: u32, level: &str, date: &str) -> Value {
        json!({"contributionCount": count, "contributionLevel": level, "date": date})
    }

    fn calendar() -> Value {
        let week1: Vec<Value> = (0..7)
            .map(|i| day(i, "FIRST_QUARTILE", &format!("2026-11-{:02}", 22 + i)))
            .collect();
        let week2 = vec![
            day(0, "NONE", "2026-11-29"),
            day(9, "FOURTH_QUARTILE", "2026-11-30"),
            day(4, "SECOND_QUARTILE", "2026-12-01"),
        ];
        json!({"data": {"viewer": {"contributionsCollection": {"contributionCalendar": {
            "totalContributions": 3036,
            "weeks": [{"contributionDays": week1}, {"contributionDays": week2}]}}}}})
    }

    #[test]
    fn parses_calendar() {
        let g = parse_calendar(&calendar()).unwrap();
        assert_eq!(g.total, 3036);
        assert_eq!(g.levels.len(), 10);
        assert_eq!(&g.levels[6..], &[1, 0, 4, 2]);
        assert_eq!(g.today, 4);
        assert_eq!(g.last_date, NaiveDate::from_ymd_opt(2026, 12, 1).unwrap());
        assert_eq!(g.streak_days, 2);
    }

    #[test]
    fn streak_counts_back_from_today_or_yesterday() {
        assert_eq!(streak(&[1, 0, 2, 3, 4]), 3);
        assert_eq!(streak(&[1, 2, 3, 0]), 3);
        assert_eq!(streak(&[1, 0, 0]), 0);
        assert_eq!(streak(&[]), 0);
    }

    #[test]
    fn data_expires_after_a_day_of_failures() {
        let fail = Arc::new(Mutex::new(false));
        let f2 = fail.clone();
        let mut g = GithubCollector::new(Box::new(move || {
            if *f2.lock().unwrap() {
                Err("logged out".into())
            } else {
                Ok(calendar())
            }
        }));
        let t0 = Instant::now();
        let hours = |h: u64| t0 + Duration::from_secs(h * 3600);
        assert!(g.poll(t0).is_some());
        *fail.lock().unwrap() = true;
        assert!(g.poll(hours(23)).is_some());
        assert!(g.poll(hours(25)).is_none());
    }

    #[test]
    fn today_and_streak_follow_the_local_date() {
        let g = parse_calendar(&calendar()).unwrap(); // ends 2026-12-01: 4 today, streak 2
        let d = |day| NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
        assert_eq!(today_and_streak(&g, d(1)), (4, 2));
        assert_eq!(today_and_streak(&g, d(2)), (0, 2)); // calendar not refreshed yet
        assert_eq!(today_and_streak(&g, d(3)), (0, 0));
    }

    #[test]
    fn bad_json_is_none() {
        assert!(parse_calendar(&json!({"errors": []})).is_none());
        let bad = json!({"data": {"viewer": {"contributionsCollection": {
            "contributionCalendar": {"totalContributions": 1, "weeks": "x"}}}}});
        assert!(parse_calendar(&bad).is_none());
    }

    #[test]
    fn polls_every_30_min_and_retries_errors_after_5() {
        let calls = Arc::new(Mutex::new(0));
        let fail = Arc::new(Mutex::new(false));
        let (c2, f2) = (calls.clone(), fail.clone());
        let mut g = GithubCollector::new(Box::new(move || {
            *c2.lock().unwrap() += 1;
            if *f2.lock().unwrap() {
                Err("offline".into())
            } else {
                Ok(calendar())
            }
        }));
        let t0 = Instant::now();
        let min = |m: u64| t0 + Duration::from_secs(m * 60);
        assert_eq!(g.poll(t0).unwrap().total, 3036);
        assert!(g.poll(min(29)).is_some());
        assert_eq!(*calls.lock().unwrap(), 1);
        *fail.lock().unwrap() = true;
        assert!(g.poll(min(31)).is_some(), "keeps the last good data");
        assert_eq!(*calls.lock().unwrap(), 2);
        g.poll(min(35));
        assert_eq!(*calls.lock().unwrap(), 2);
        g.poll(min(37));
        assert_eq!(*calls.lock().unwrap(), 3);
    }
}

//! Panic reports for desktop Rust apps.
//!
//! - On a panic, the hook writes a report to the app's data folder and then runs the hook that
//!   was there before (so the usual message still prints). Nothing is sent while the program is
//!   going down.
//! - On the next start, [`Reporter::next_step`] says what to do with reports left on disk:
//!   send them (the user said "always"), ask the user once ([`NextStep::Ask`]), or nothing.
//!   [`Reporter::answer`] records the choice; [`Reporter::send_pending`] uploads on a thread.
//! - The stack goes up as raw frames (module, debug id, offset), not names: release builds ship
//!   without debug info. Each release uploads its Breakpad symbols to the server, which names the
//!   frames. See the README.
//!
//! The ingest key is the app's own, compiled in at release time:
//!
//! ```no_run
//! let reporter = crash_report::install(crash_report::Config::new(
//!     env!("CARGO_PKG_VERSION"),
//!     option_env!("CRASH_REPORTER_KEY"),
//!     std::env::temp_dir().join("my-app"),
//! ));
//! match reporter.next_step() {
//!     crash_report::NextStep::Send => reporter.send_pending(),
//!     crash_report::NextStep::Ask(count) => { /* show the prompt, then reporter.answer(..) */ }
//!     crash_report::NextStep::Nothing => {}
//! }
//! ```
//!
//! A build without a key (local and fork builds) still saves reports but never offers to send
//! them.

mod modules;
#[cfg(feature = "agg-gui")]
pub mod prompt;
mod report;
mod upload;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use modules::NativeFrame;
pub use report::Report;

/// The live CrashReporter service.
pub const DEFAULT_URL: &str = "https://fast.matterhackers.com/crash-reporter";

/// Set to point uploads at another server (a local CrashReporter while testing).
pub const URL_ENVIRONMENT_VARIABLE: &str = "CRASH_REPORTER_URL";

const REPORTS_FOLDER: &str = "crash-reports";
const CONSENT_FILE: &str = "consent.txt";

/// How an app reports crashes.
#[derive(Clone, Debug)]
pub struct Config {
    /// The release version reports carry (`env!("CARGO_PKG_VERSION")`).
    pub version: String,
    /// The app's ingest key, or `None` in a build that must never upload.
    pub key: Option<String>,
    /// The app's per-user data folder; reports go in its `crash-reports` folder.
    pub data_dir: PathBuf,
    /// The service's base URL.
    pub url: String,
}

impl Config {
    /// `key` is `option_env!("CRASH_REPORTER_KEY")`: set from the repository's secret in the
    /// release build only. A blank key counts as none.
    pub fn new(version: &str, key: Option<&str>, data_dir: impl Into<PathBuf>) -> Self {
        let url = std::env::var(URL_ENVIRONMENT_VARIABLE)
            .ok()
            .filter(|url| !url.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_URL.to_string());
        Self {
            version: version.to_string(),
            key: key
                .map(str::trim)
                .filter(|k| !k.is_empty())
                .map(str::to_string),
            data_dir: data_dir.into(),
            url: url.trim_end_matches('/').to_string(),
        }
    }

    fn reports_dir(&self) -> PathBuf {
        self.data_dir.join(REPORTS_FOLDER)
    }
}

/// What the user said about sending crash reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consent {
    /// Not asked yet, or "just this once" last time: ask on the next crash.
    Ask,
    Always,
    Never,
}

/// The user's answer to the prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Send these reports; ask again next time.
    SendOnce,
    /// Send these and every later report without asking.
    Always,
    /// Delete these reports and never ask again.
    Never,
    /// Delete these reports; ask again next time.
    DontSend,
}

/// What the app should do at start-up about reports left on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextStep {
    Nothing,
    /// Send them now ([`Reporter::send_pending`]); the user said "always".
    Send,
    /// Ask the user about this many reports, then pass their [`Answer`] on.
    Ask(usize),
}

/// The app's handle on its crash reports; cheap to clone.
#[derive(Clone, Debug)]
pub struct Reporter {
    config: Arc<Config>,
}

/// Install the panic hook and return the handle for the start-up steps. Call once, early.
pub fn install(config: Config) -> Reporter {
    let reporter = Reporter {
        config: Arc::new(config),
    };
    let hook_reporter = reporter.clone();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let report = report::from_panic(info, &hook_reporter.config.version);
        // A failure to save cannot be reported anywhere useful; the previous hook still runs.
        let _ = hook_reporter.save(&report);
        previous(info);
    }));
    reporter
}

impl Reporter {
    /// A handle without the panic hook, for reading and sending reports (tests, tools).
    pub fn without_hook(config: Config) -> Self {
        Self {
            config: Arc::new(config),
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Whether this build can send reports at all (it was built with a key).
    pub fn can_send(&self) -> bool {
        self.config.key.is_some()
    }

    /// Write a report to the reports folder; returns its path.
    pub fn save(&self, report: &Report) -> std::io::Result<PathBuf> {
        let dir = self.config.reports_dir();
        fs::create_dir_all(&dir)?;
        let stamp = report.occurred_at.replace(':', "-");
        let path = dir.join(format!("crash-{stamp}-{}.json", std::process::id()));
        let json = serde_json::to_vec_pretty(report).map_err(std::io::Error::other)?;
        fs::write(&path, json)?;
        Ok(path)
    }

    /// The reports on disk, oldest first, with their paths.
    pub fn pending(&self) -> Vec<(PathBuf, Report)> {
        let Ok(entries) = fs::read_dir(self.config.reports_dir()) else {
            return Vec::new();
        };
        let mut reports: Vec<(PathBuf, Report)> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| is_report_file(path))
            .filter_map(|path| {
                let report = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
                Some((path, report))
            })
            .collect();
        reports.sort_by(|a, b| a.0.cmp(&b.0));
        reports
    }

    pub fn consent(&self) -> Consent {
        match fs::read_to_string(self.config.reports_dir().join(CONSENT_FILE)) {
            Ok(text) if text.trim() == "always" => Consent::Always,
            Ok(text) if text.trim() == "never" => Consent::Never,
            _ => Consent::Ask,
        }
    }

    fn set_consent(&self, consent: Consent) -> std::io::Result<()> {
        let dir = self.config.reports_dir();
        fs::create_dir_all(&dir)?;
        let path = dir.join(CONSENT_FILE);
        match consent {
            Consent::Ask => match fs::remove_file(&path) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
                _ => Ok(()),
            },
            Consent::Always => fs::write(path, "always"),
            Consent::Never => fs::write(path, "never"),
        }
    }

    /// What to do about reports on disk, at start-up.
    pub fn next_step(&self) -> NextStep {
        let count = self.pending().len();
        if count == 0 || !self.can_send() {
            return NextStep::Nothing;
        }
        match self.consent() {
            Consent::Always => NextStep::Send,
            Consent::Never => {
                self.discard_pending();
                NextStep::Nothing
            }
            Consent::Ask => NextStep::Ask(count),
        }
    }

    /// Record the user's answer to the prompt and act on it.
    pub fn answer(&self, answer: Answer) {
        match answer {
            Answer::SendOnce => self.send_pending(),
            Answer::Always => {
                let _ = self.set_consent(Consent::Always);
                self.send_pending();
            }
            Answer::Never => {
                let _ = self.set_consent(Consent::Never);
                self.discard_pending();
            }
            Answer::DontSend => self.discard_pending(),
        }
    }

    /// Delete every report on disk.
    pub fn discard_pending(&self) {
        for (path, _) in self.pending() {
            let _ = fs::remove_file(path);
        }
    }

    /// Upload the reports on disk on a background thread, deleting each one the server takes
    /// (or refuses for good); a network failure leaves it for the next start.
    pub fn send_pending(&self) {
        let reporter = self.clone();
        let _ = std::thread::Builder::new()
            .name("crash-report upload".into())
            .spawn(move || {
                let _ = reporter.send_pending_now();
            });
    }

    /// [`Reporter::send_pending`] on this thread; returns how many reports went up.
    pub fn send_pending_now(&self) -> usize {
        let Some(key) = self.config.key.as_deref() else {
            return 0;
        };
        let mut sent = 0;
        for (path, report) in self.pending() {
            match upload::send(&self.config.url, key, &report) {
                upload::Outcome::Accepted => {
                    sent += 1;
                    let _ = fs::remove_file(&path);
                }
                upload::Outcome::Refused => {
                    let _ = fs::remove_file(&path);
                }
                upload::Outcome::TryLater => break,
            }
        }
        sent
    }
}

fn is_report_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("crash-") && name.ends_with(".json"))
}

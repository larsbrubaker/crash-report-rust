//! A crash report: what the panic hook writes to disk and the upload sends, in the shape the
//! CrashReporter service's `POST /api/v1/reports` takes.

use std::panic::PanicHookInfo;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::modules::{self, NativeFrame};

/// The body of one report. Kept as JSON on disk between the crash and the next start.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Report {
    pub exception_type: String,
    pub exception_message: String,
    /// Always empty from here: `native_frames` carries the stack, and the server names it.
    pub frames: Vec<String>,
    pub native_frames: Vec<serde_json::Value>,
    pub app_version: String,
    pub os_description: String,
    pub occurred_at: String,
    pub context: serde_json::Map<String, serde_json::Value>,
}

/// The report for a panic happening now on this thread.
pub fn from_panic(info: &PanicHookInfo<'_>, app_version: &str) -> Report {
    let message = if let Some(text) = info.payload().downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = info.payload().downcast_ref::<String>() {
        text.clone()
    } else {
        "panic with a non-string payload".to_string()
    };

    let modules = modules::loaded_modules();
    let backtrace = backtrace::Backtrace::new_unresolved();
    let native_frames: Vec<NativeFrame> = backtrace
        .frames()
        .iter()
        .map(|frame| modules::frame_for(frame.ip() as u64, &modules))
        .collect();

    let mut context = serde_json::Map::new();
    if let Some(location) = info.location() {
        context.insert(
            "location".into(),
            format!(
                "{}:{}:{}",
                scrub(location.file()),
                location.line(),
                location.column()
            )
            .into(),
        );
    }
    if let Some(name) = std::thread::current().name() {
        context.insert("thread".into(), name.into());
    }

    Report {
        exception_type: "panic".to_string(),
        exception_message: scrub(&message),
        frames: Vec::new(),
        native_frames: native_frames
            .into_iter()
            .map(|frame| serde_json::to_value(frame).unwrap_or_default())
            .collect(),
        app_version: app_version.to_string(),
        os_description: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        occurred_at: utc_now(),
        context,
    }
}

/// The text with the user's home folder replaced by `~`: messages and paths often hold it, and
/// with it the user's name.
pub fn scrub(text: &str) -> String {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    match home.map(|h| h.to_string_lossy().into_owned()) {
        Some(home) if home.len() > 3 => {
            let mut out = text.replace(&home, "~");
            let other_slashes = home.replace('\\', "/");
            if other_slashes != home {
                out = out.replace(&other_slashes, "~");
            }
            out
        }
        _ => text.to_string(),
    }
}

/// Now as ISO 8601 UTC, to the second (`2026-12-10T20:17:26Z`).
pub fn utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    iso8601(secs)
}

fn iso8601(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_are_iso_8601_utc() {
        assert_eq!(iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601(1_796_934_646), "2026-12-10T20:30:46Z");
        assert_eq!(iso8601(951_782_400), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn the_home_folder_is_scrubbed() {
        let home = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap();
        let text = format!("could not open {home}/notes.txt");
        assert_eq!(scrub(&text), "could not open ~/notes.txt");
    }
}

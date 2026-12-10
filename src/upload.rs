//! Posting one report to the service.

use crate::report::Report;

pub enum Outcome {
    /// The server stored it.
    Accepted,
    /// The server will never take it (bad key, switched-off app, malformed or too big): drop it
    /// rather than retry it on every start.
    Refused,
    /// No answer, or a server error: keep it for the next start.
    TryLater,
}

pub fn send(base_url: &str, key: &str, report: &Report) -> Outcome {
    let Ok(body) = serde_json::to_vec(report) else {
        return Outcome::Refused;
    };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .build()
        .into();
    let response = agent
        .post(&format!("{base_url}/api/v1/reports"))
        .header("X-CrashReporter-Key", key)
        .header("Content-Type", "application/json")
        .send(&body[..]);
    match response {
        Ok(response) => classify(response.status().as_u16()),
        Err(_) => Outcome::TryLater,
    }
}

fn classify(status: u16) -> Outcome {
    match status {
        200..=299 => Outcome::Accepted,
        // 429 and 408 are worth another try; other client errors are not.
        408 | 429 => Outcome::TryLater,
        400..=499 => Outcome::Refused,
        _ => Outcome::TryLater,
    }
}

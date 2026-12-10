//! The whole flow against a stand-in server: a real panic is saved, the next start asks, the
//! answer is remembered, and the report goes up with the key and the raw frames.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;

use crash_report::{Answer, Config, Consent, NextStep, Reporter};

/// A one-request-per-connection HTTP server answering every request with `status`; sends each
/// request's headers and body down the channel.
fn stand_in_server(status: u16) -> (String, mpsc::Receiver<(String, Vec<u8>)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                head.push_str(&line);
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let reply = format!(
                "HTTP/1.1 {status} X\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
            );
            stream.write_all(reply.as_bytes()).unwrap();
            tx.send((head, body)).unwrap();
        }
    });
    (url, rx)
}

fn config(dir: &std::path::Path, url: &str, key: Option<&str>) -> Config {
    let mut config = Config::new("1.2.3", key, dir);
    config.url = url.to_string();
    config
}

#[inline(never)]
fn load_settings() {
    panic!("settings file is corrupt");
}

#[test]
fn a_panic_is_saved_asked_about_sent_and_remembered() {
    let dir = std::env::temp_dir().join(format!("crash-report-flow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (url, requests) = stand_in_server(201);

    // The crash: the hook saves a report, then the default hook prints as usual.
    let reporter = crash_report::install(config(&dir, &url, Some("cr_test_key")));
    assert!(std::panic::catch_unwind(load_settings).is_err());
    let pending = reporter.pending();
    assert_eq!(pending.len(), 1);
    let report = &pending[0].1;
    assert_eq!(report.exception_type, "panic");
    assert_eq!(report.exception_message, "settings file is corrupt");
    assert_eq!(report.app_version, "1.2.3");
    assert!(report.context["location"]
        .as_str()
        .unwrap()
        .contains("flow.rs"));
    let exe = std::env::current_exe().unwrap();
    let exe_name = exe.file_name().unwrap().to_str().unwrap();
    let own_frames = report
        .native_frames
        .iter()
        .filter(|frame| frame["module"] == exe_name)
        .count();
    assert!(own_frames >= 2, "{:#?}", report.native_frames);
    assert!(report
        .native_frames
        .iter()
        .filter(|frame| frame["module"] == exe_name)
        .all(|frame| frame["debug_id"].as_str().is_some_and(|id| id.len() >= 33)));

    // The next start: one report to ask about.
    let next_start = Reporter::without_hook(config(&dir, &url, Some("cr_test_key")));
    assert_eq!(next_start.next_step(), NextStep::Ask(1));

    // "Always": sent with the key, and remembered.
    next_start.answer(Answer::Always);
    let (head, body) = requests
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    assert!(head.starts_with("POST /api/v1/reports "), "{head}");
    assert!(head
        .to_ascii_lowercase()
        .contains("x-crashreporter-key: cr_test_key"));
    let sent: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(sent["exception_message"], "settings file is corrupt");
    assert!(sent["native_frames"].as_array().unwrap().len() >= 2);
    wait_until(|| next_start.pending().is_empty());
    assert_eq!(next_start.consent(), Consent::Always);

    // A later crash goes up without asking.
    next_start.save(report).unwrap();
    assert_eq!(next_start.next_step(), NextStep::Send);

    // A build without a key never offers to send.
    let keyless = Reporter::without_hook(config(&dir, &url, None));
    assert_eq!(keyless.next_step(), NextStep::Nothing);

    // "Never" deletes the reports and stops asking.
    let reporter = Reporter::without_hook(config(&dir, &url, Some("cr_test_key")));
    reporter.answer(Answer::Never);
    assert!(reporter.pending().is_empty());
    reporter.save(report).unwrap();
    assert_eq!(reporter.next_step(), NextStep::Nothing);
    assert!(reporter.pending().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_refused_report_is_dropped_and_an_unreachable_server_keeps_it() {
    let dir = std::env::temp_dir().join(format!("crash-report-refused-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let report = crash_report::Report {
        exception_type: "panic".into(),
        exception_message: "boom".into(),
        frames: vec![],
        native_frames: vec![],
        app_version: "1.2.3".into(),
        os_description: "test".into(),
        occurred_at: "2026-12-10T00:00:00Z".into(),
        context: Default::default(),
    };

    // Nothing listens on port 9 of localhost: the report stays for the next start.
    let unreachable = Reporter::without_hook(config(&dir, "http://127.0.0.1:9", Some("k")));
    unreachable.save(&report).unwrap();
    assert_eq!(unreachable.send_pending_now(), 0);
    assert_eq!(unreachable.pending().len(), 1);

    // A 401 will never change: the report is dropped.
    let (url, _requests) = stand_in_server(401);
    let refused = Reporter::without_hook(config(&dir, &url, Some("k")));
    assert_eq!(refused.send_pending_now(), 0);
    assert!(refused.pending().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

fn wait_until(done: impl Fn() -> bool) {
    for _ in 0..100 {
        if done() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("timed out");
}

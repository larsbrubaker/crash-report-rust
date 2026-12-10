//! Panics once, leaving a report in the folder given as the first argument (CI's contract
//! check reads it beside the Breakpad symbols dump_syms makes for this program).

#[inline(never)]
fn load_settings(path: &str) -> String {
    panic!("settings file {path} is corrupt");
}

fn main() {
    let dir = std::env::args()
        .nth(1)
        .expect("usage: crash_demo <reports folder>");
    let _reporter = crash_report::install(crash_report::Config::new(
        env!("CARGO_PKG_VERSION"),
        None,
        dir,
    ));
    let settings = load_settings(std::hint::black_box("settings.json"));
    println!("{settings}");
}

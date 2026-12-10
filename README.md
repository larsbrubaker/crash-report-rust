# crash-report

Panic reports for desktop Rust apps, sent to the MatterHackers
[CrashReporter](https://fast.matterhackers.com/crash-reporter/) service.

- **On a panic** the hook saves a report (message, location, version, OS and the raw stack) in
  the app's data folder, then runs the hook that was there before. Nothing is sent while the
  program is going down.
- **On the next start** the app asks the user once: send this report, always send, don't send,
  or never ask again. The answer is remembered. With "always", later reports go up without
  asking.
- **Release builds ship no debug information.** The stack goes up as raw frames (module, debug
  id, offset). Each release uploads its Breakpad symbols to the service, which turns the frames
  into function names and source lines and groups the same bug across builds.
- The user's home folder is replaced by `~` in messages and paths.

## Use

```rust
let reporter = crash_report::install(crash_report::Config::new(
    env!("CARGO_PKG_VERSION"),
    option_env!("CRASH_REPORTER_KEY"),
    data_dir, // the app's per-user folder; reports go in its crash-reports folder
));
match reporter.next_step() {
    crash_report::NextStep::Send => reporter.send_pending(),
    crash_report::NextStep::Ask(count) => { /* ask, then reporter.answer(answer) */ }
    crash_report::NextStep::Nothing => {}
}
```

`CRASH_REPORTER_KEY` is the app's ingest key, a GitHub secret set only in the release build.
A build without it (local builds, forks) saves reports but never offers to send them.
`CRASH_REPORTER_URL` at run time points uploads at another server, such as a local
CrashReporter.

## Symbols

The rust-apps family's shared release workflow (NativeInstaller's `rust-app-release.yml`)
builds with `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`, makes a Breakpad `.sym` file with
Mozilla's `dump_syms` from the PDB (Windows), dSYM (macOS) or ELF (Linux), uploads it to
`POST /crash-reporter/api/v1/symbols` with the ingest key, and ships the program without the
debug information.

CI checks the contract with real files on all three systems: a release build of
`examples/crash_demo.rs` panics, `dump_syms` makes its symbols, and `ci/check_contract.py`
checks that the report's debug id is the symbol file's and that its frames resolve to the
function that panicked.

## License

MIT

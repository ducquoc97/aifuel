use super::parse::{find_code, find_url, strip_ansi, wants_paste};
use super::*;
use std::fs;
use std::sync::atomic::AtomicU32;

#[test]
fn claude_output_yields_the_url_without_the_hyperlink_escapes() {
    let _serial = serial();
    let raw = "Opening browser to sign in\u{2026}\nIf the browser didn't open, visit:\n\
        \u{1b}]8;;https://claude.ai/oauth/authorize?z=1\u{7}https://claude.ai/oauth/authorize?z=1\u{1b}]8;;\u{7}\n\
        Paste code here if prompted > ";
    let text = strip_ansi(raw);
    assert_eq!(
        find_url(&text).as_deref(),
        Some("https://claude.ai/oauth/authorize?z=1")
    );
    assert!(wants_paste(&text));
    assert_eq!(find_code(&text), None);
}

#[test]
fn codex_device_output_yields_link_and_code() {
    let _serial = serial();
    let raw = "Welcome to Codex [v\u{1b}[90m0.173.0\u{1b}[0m]\n\
        1. Open this link\n   \u{1b}[94mhttps://auth.openai.com/codex/device\u{1b}[0m\n\
        2. Enter this one-time code \u{1b}[90m(expires in 15 minutes)\u{1b}[0m\n   \u{1b}[94mH5YV-XK8JQ\u{1b}[0m\n";
    let text = strip_ansi(raw);
    assert_eq!(
        find_url(&text).as_deref(),
        Some("https://auth.openai.com/codex/device")
    );
    assert_eq!(find_code(&text).as_deref(), Some("H5YV-XK8JQ"));
    assert!(!wants_paste(&text));
}

#[test]
fn ordinary_words_are_not_device_codes() {
    let _serial = serial();
    assert_eq!(find_code("Starting local login server on 127.0.0.1"), None);
    assert_eq!(find_code("see https://x.test/a-b and ABCD-EFGH"), None);
    assert_eq!(find_url("visit https://"), None);
}

/// Jobs are global and a new sign-in cancels any other for its harness, so
/// these tests must not overlap.
fn serial() -> std::sync::MutexGuard<'static, ()> {
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn scratch_dir() -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/login-tests")
        .join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn script(pending: &Path, body: &str) -> Command {
    let mut command = Command::new("sh");
    command.arg("-c").arg(body).env("PENDING", pending);
    command
}

fn wait_for(id: &str, done: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..100 {
        if let Ok(view) = status(id)
            && done(&view)
        {
            return view;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!(
        "job {id} never reached the expected state: {:?}",
        status(id)
    );
}

fn ok_finish() -> Finish {
    Box::new(|dir| {
        fs::read_to_string(dir.join("auth.json"))
            .map(|who| json!({ "label": who.trim() }))
            .map_err(|error| error.to_string())
    })
}

#[test]
fn job_surfaces_url_takes_pasted_code_and_registers_on_success() {
    let _serial = serial();
    let pending = scratch_dir();
    let command = script(
        &pending,
        "echo 'visit https://example.test/signin?x=1'; printf 'Paste code here > '; \
         read code; echo \"$code\" > \"$PENDING/auth.json\"",
    );
    let id = launch(command, pending.clone(), Provider::Codex, ok_finish()).unwrap();
    let view = wait_for(&id, |v| v["prompt"].is_string());
    assert_eq!(view["url"], "https://example.test/signin?x=1");
    assert_eq!(view["state"], "running");
    input(&id, " pasted-code ").unwrap();
    let view = wait_for(&id, |v| v["state"] == "done");
    assert_eq!(view["account"]["label"], "pasted-code");
    assert!(!pending.exists(), "the pending profile is removed");
}

#[test]
fn failed_login_reports_the_last_line_and_cleans_up() {
    let _serial = serial();
    let pending = scratch_dir();
    let command = script(&pending, "echo starting; echo 'access denied' >&2; exit 3");
    let id = launch(command, pending.clone(), Provider::Claude, ok_finish()).unwrap();
    let view = wait_for(&id, |v| v["state"] == "failed");
    let error = view["error"].as_str().unwrap();
    assert!(error.contains("access denied"), "{error}");
    assert!(!pending.exists());
}

#[test]
fn cancel_kills_the_login_and_removes_the_pending_profile() {
    let _serial = serial();
    let pending = scratch_dir();
    let command = script(&pending, "echo https://example.test/x; sleep 30");
    let id = launch(command, pending.clone(), Provider::Copilot, ok_finish()).unwrap();
    wait_for(&id, |v| v["url"].is_string());
    cancel(&id).unwrap();
    assert!(status(&id).is_err(), "a cancelled job is forgotten");
    for _ in 0..100 {
        if !pending.exists() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("pending profile was not removed");
}

#[cfg(unix)]
#[test]
fn cancel_also_ends_a_wrapper_scripts_child() {
    let _serial = serial();
    let pending = scratch_dir();
    let pid_file = pending.with_extension("pid");
    let command = script(
        &pending,
        &format!(
            "sleep 300 & echo $! > '{}'; echo https://example.test/x; wait",
            pid_file.display()
        ),
    );
    let id = launch(command, pending, Provider::Claude, ok_finish()).unwrap();
    wait_for(&id, |v| v["url"].is_string());
    let pid = fs::read_to_string(&pid_file).unwrap().trim().to_owned();
    cancel(&id).unwrap();
    for _ in 0..100 {
        let alive = Command::new("kill")
            .args(["-0", &pid])
            .status()
            .unwrap()
            .success();
        if !alive {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("the login's child process {pid} survived cancel");
}

//! Browser-driven sign-in: run the harness's own login command without a
//! terminal, surface its URL / device code, and register the account when
//! the command exits successfully. One background job per sign-in.

mod parse;
#[cfg(test)]
mod tests;

use super::fsutil::create_private_dir;
use super::ops::register_pending;
use super::quota::invalidate;
use super::spec::Provider;
use super::store::Store;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

/// A sign-in nobody finished is killed after this long, and a finished one
/// is forgotten after it.
const JOB_TTL: Duration = Duration::from_secs(10 * 60);
const OUTPUT_CAP: usize = 64 * 1024;

#[derive(Clone, Copy, Serialize, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub(super) enum State {
    Running,
    Done,
    Failed,
}

/// What the dashboard polls. `url`, `code` and `prompt` stick once seen.
#[derive(Serialize, Clone, Debug)]
pub(super) struct View {
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

struct Output {
    view: View,
    raw: Vec<u8>,
    /// The last stderr line, which is where a failing CLI explains itself.
    last_error: Option<String>,
}

/// Reads the login the command left in the pending directory and registers it.
type Finish = Box<dyn FnOnce(&Path) -> Result<Value, String> + Send>;

pub(super) struct Job {
    provider: Provider,
    output: Mutex<Output>,
    child: Mutex<Child>,
    stdin: Mutex<Option<ChildStdin>>,
    cancelled: AtomicBool,
}

static JOBS: LazyLock<Mutex<HashMap<String, Arc<Job>>>> = LazyLock::new(Default::default);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Job {
    fn view(&self) -> View {
        lock(&self.output).view.clone()
    }

    fn text(&self) -> String {
        parse::strip_ansi(&String::from_utf8_lossy(&lock(&self.output).raw))
    }

    fn feed(&self, chunk: &[u8], stderr: bool) {
        let mut output = lock(&self.output);
        if stderr {
            let text = parse::strip_ansi(&String::from_utf8_lossy(chunk));
            if let Some(line) = text.lines().map(str::trim).rfind(|line| !line.is_empty()) {
                output.last_error = Some(line.to_owned());
            }
        }
        output.raw.extend_from_slice(chunk);
        if output.raw.len() > OUTPUT_CAP {
            let excess = output.raw.len() - OUTPUT_CAP;
            output.raw.drain(..excess);
        }
        let text = parse::strip_ansi(&String::from_utf8_lossy(&output.raw));
        let view = &mut output.view;
        view.url = view.url.take().or_else(|| parse::find_url(&text));
        view.code = view.code.take().or_else(|| parse::find_code(&text));
        if view.prompt.is_none() && parse::wants_paste(&text) {
            view.prompt = Some("Paste code here".to_owned());
        }
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let mut child = lock(&self.child);
        // Harness launchers are often wrapper scripts; the real login is a
        // grandchild, so end the whole process group the job started.
        #[cfg(unix)]
        let _ = Command::new("kill")
            .args(["-TERM", "--", &format!("-{}", child.id())])
            .stderr(Stdio::null())
            .status();
        let _ = child.kill();
    }
}

/// Run `command` as a login job and return its id. `pending` is removed
/// however the job ends.
fn launch(
    mut command: Command,
    pending: PathBuf,
    provider: Provider,
    finish: Finish,
) -> Result<String, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            let _ = std::fs::remove_dir_all(&pending);
            format!("could not start {program}: {error}")
        })?;
    let pipes: [Option<Box<dyn Read + Send>>; 2] = [
        child.stdout.take().map(|p| Box::new(p) as _),
        child.stderr.take().map(|p| Box::new(p) as _),
    ];
    let stdin = child.stdin.take();
    let job = Arc::new(Job {
        provider,
        output: Mutex::new(Output {
            view: View {
                state: State::Running,
                url: None,
                code: None,
                prompt: None,
                account: None,
                error: None,
            },
            raw: Vec::new(),
            last_error: None,
        }),
        child: Mutex::new(child),
        stdin: Mutex::new(stdin),
        cancelled: AtomicBool::new(false),
    });
    let readers: Vec<_> = pipes
        .into_iter()
        .zip([false, true])
        .filter_map(|(pipe, stderr)| pipe.map(|pipe| (pipe, stderr)))
        .map(|(mut pipe, stderr)| {
            let job = Arc::clone(&job);
            thread::spawn(move || {
                let mut buffer = [0u8; 4096];
                while let Ok(read) = pipe.read(&mut buffer) {
                    if read == 0 {
                        break;
                    }
                    job.feed(&buffer[..read], stderr);
                }
            })
        })
        .collect();

    let id = new_id();
    {
        // Two sign-ins of one harness would fight over its callback port.
        let mut jobs = lock(&JOBS);
        jobs.retain(|_, other| {
            let rival = other.provider == provider;
            if rival {
                other.cancel();
            }
            !rival
        });
        jobs.insert(id.clone(), Arc::clone(&job));
    }
    let key = id.clone();
    thread::spawn(move || {
        let started = Instant::now();
        let status = loop {
            let exited = lock(&job.child).try_wait();
            match exited {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {}
                Err(error) => break Err(error),
            }
            if started.elapsed() > JOB_TTL {
                job.cancel();
            }
            thread::sleep(Duration::from_millis(100));
        };
        // A grandchild can hold the pipes open; do not wait on it forever.
        let drain = Instant::now();
        while readers.iter().any(|reader| !reader.is_finished())
            && drain.elapsed() < Duration::from_millis(500)
        {
            thread::sleep(Duration::from_millis(20));
        }
        let result = match status {
            _ if job.cancelled.load(Ordering::SeqCst) => Err("cancelled".to_owned()),
            Ok(status) if status.success() => finish(&pending),
            Ok(status) => {
                let text = job.text();
                let last_error = lock(&job.output).last_error.clone();
                let last = last_error
                    .as_deref()
                    .or_else(|| text.lines().map(str::trim).rfind(|line| !line.is_empty()));
                Err(match last {
                    Some(line) => format!("{program} exited with {status}: {line}"),
                    None => format!("{program} exited with {status}"),
                })
            }
            Err(error) => Err(format!("could not wait for {program}: {error}")),
        };
        let _ = std::fs::remove_dir_all(&pending);
        *lock(&job.stdin) = None;
        {
            let mut output = lock(&job.output);
            match result {
                Ok(account) => {
                    output.view.state = State::Done;
                    output.view.account = Some(account);
                }
                Err(error) => {
                    output.view.state = State::Failed;
                    output.view.error = Some(error);
                }
            }
            output.view.prompt = None;
        }
        thread::sleep(JOB_TTL);
        lock(&JOBS).remove(&key);
    });
    Ok(id)
}

fn new_id() -> String {
    use sha2::{Digest, Sha256};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let digest = Sha256::digest(format!(
        "{nanos}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    digest
        .iter()
        .take(12)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Start signing a new `provider` account in. Returns the job id.
pub fn start(store: Store, provider: Provider) -> Result<String, String> {
    let spec = provider.spec();
    let (program, args) = spec
        .login_command
        .split_first()
        .expect("login command is never empty");
    let pending = store.profile_dir(provider, &format!(".pending-{}", new_id()));
    create_private_dir(&pending)?;
    let mut command = Command::new(program);
    command
        .args(args)
        .env(spec.env_var, &pending)
        .env("NO_COLOR", "1");
    launch(
        command,
        pending,
        provider,
        Box::new(move |dir| {
            let (account, outcome) = register_pending(&store, provider, dir, None)?;
            invalidate();
            Ok(json!({ "label": account.label, "outcome": format!("{outcome:?}") }))
        }),
    )
}

fn find(id: &str) -> Result<Arc<Job>, String> {
    lock(&JOBS)
        .get(id)
        .cloned()
        .ok_or_else(|| "that sign-in is no longer running".to_owned())
}

pub fn status(id: &str) -> Result<Value, String> {
    serde_json::to_value(find(id)?.view()).map_err(|error| error.to_string())
}

/// Write `text` plus a newline to the login command's stdin.
pub fn input(id: &str, text: &str) -> Result<Value, String> {
    let job = find(id)?;
    {
        let mut stdin = lock(&job.stdin);
        let pipe = stdin.as_mut().ok_or("the sign-in has finished")?;
        pipe.write_all(text.trim().as_bytes())
            .and_then(|()| pipe.write_all(b"\n"))
            .and_then(|()| pipe.flush())
            .map_err(|error| format!("could not send the code: {error}"))?;
    }
    lock(&job.output).view.prompt = None;
    Ok(json!({ "ok": true }))
}

/// Kill the login command; its pending profile directory goes with it.
pub fn cancel(id: &str) -> Result<Value, String> {
    if let Some(job) = lock(&JOBS).remove(id) {
        job.cancel();
    }
    Ok(json!({ "ok": true }))
}

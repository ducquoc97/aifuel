#![cfg(target_os = "linux")]
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::fs::PermissionsExt,
    os::unix::net::UnixStream,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
#[allow(dead_code)]
#[path = "../support/mod.rs"]
mod support;
use support::TestDirectory;

fn cmd(home: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_aifuel"));
    c.env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("AIFUEL_CODEX_BIN", home.join("bin/codex"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", home.join("bin").display()),
        )
        .env_remove("CODEX_HOME")
        .env_remove("CODEX_SQLITE_HOME")
        .args(args);
    c
}
fn ok(home: &Path, args: &[&str]) -> String {
    let out = cmd(home, args).output().unwrap();
    assert!(
        out.status.success(),
        "{:?}: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}
fn auth(account: &str, token: &str) -> String {
    format!(
        r#"{{"tokens":{{"account_id":"{account}","access_token":"{token}","refresh_token":"{token}-refresh"}}}}"#
    )
}
struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn managed_server_switches_dedicated_logins_without_copying_default_grants() {
    let dir = TestDirectory::new("codex-daemon");
    let home = dir.path();
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::create_dir_all(home.join("bin")).unwrap();
    assert!(ok(home, &["account", "codex-daemon", "status"]).contains("stopped"));
    fs::write(home.join(".codex/auth.json"), auth("a", "default-a")).unwrap();
    ok(home, &["account", "add", "codex", "--id", "a"]);
    fs::write(home.join(".codex/auth.json"), auth("b", "default-b")).unwrap();
    ok(home, &["account", "add", "codex", "--id", "b"]);
    let fake = home.join("bin/codex");
    fs::write(&fake, r##"#!/usr/bin/python3
import os, sys, socket, signal
args = sys.argv[1:]
if args == ['--version']:
 print('codex-cli 0.174.0'); sys.exit(0)
if args[-1:] == ['login']:
 account = open(os.path.join(os.environ['HOME'], 'next-account')).read().strip()
 import json
 with open(os.path.join(os.environ['CODEX_HOME'], 'auth.json'), 'w') as f:
  json.dump({'tokens':{'account_id':account,'access_token':'fresh-'+account,'refresh_token':'fresh-refresh-'+account}}, f)
 sys.exit(0)
if args[:1] == ['app-server']:
 if os.path.exists(os.path.join(os.environ['HOME'], 'hang-a-start')) and __import__('json').load(open(os.path.join(os.environ['CODEX_HOME'],'auth.json')))['tokens']['account_id'] == 'a':
  import ctypes, time
  ctypes.CDLL(None).prctl(1, 9)
  open(os.path.join(os.environ['HOME'], 'hung-target-pid'), 'w').write(str(os.getpid()))
  while True: time.sleep(1)
 if os.path.exists(os.path.join(os.environ['HOME'], 'fail-all-restarts')): sys.exit(9)
 if os.path.exists(os.path.join(os.environ['HOME'], 'fail-b-slow')) and __import__('json').load(open(os.path.join(os.environ['CODEX_HOME'],'auth.json')))['tokens']['account_id'] == 'b':
  __import__('time').sleep(1.5); sys.exit(9)
 path = args[-1].removeprefix('unix://')
 try: os.unlink(path)
 except FileNotFoundError: pass
 s = socket.socket(socket.AF_UNIX); s.bind(path); s.listen()
 with open(os.path.join(os.environ['HOME'],'server.log'),'a') as f: f.write(__import__('json').load(open(os.path.join(os.environ['CODEX_HOME'],'auth.json')))['tokens']['account_id']+'\n')
 with open(os.path.join(os.environ['HOME'],'sqlite.log'),'a') as f: f.write(os.environ['CODEX_SQLITE_HOME']+'\n')
 def stop(*_):
  if os.path.exists(os.path.join(os.environ['HOME'], 'delay-drain')):
   __import__('time').sleep(3)
  s.close(); os.unlink(path); sys.exit(0)
 signal.signal(signal.SIGHUP, stop)
 while True:
  try:
   c,_ = s.accept(); c.settimeout(2)
   request = c.recv(4096).decode('ascii')
   if 'Sec-WebSocket-Key:' in request:
    import base64, hashlib
    key = next(l.split(':',1)[1].strip() for l in request.split('\r\n') if l.lower().startswith('sec-websocket-key:'))
    accept = base64.b64encode(hashlib.sha1((key+'258EAFA5-E914-47DA-95CA-C5AB0DC85B11').encode()).digest()).decode()
    c.sendall(('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: '+accept+'\r\n\r\n').encode())
    while True:
     header = c.recv(2)
     if not header: break
     if header[0] & 15 == 8: break
     length = header[1] & 127
     if length == 126: length = int.from_bytes(c.recv(2), 'big')
     mask = c.recv(4)
     payload = b''
     while len(payload) < length: payload += c.recv(length-len(payload))
     payload = bytes(b ^ mask[i % 4] for i,b in enumerate(payload))
     message = __import__('json').loads(payload)
     if 'id' not in message: continue
     method = message['method']
     if method == 'thread/loaded/list' and os.path.exists(os.path.join(os.environ['HOME'], 'stall-inspection')):
      open(os.path.join(os.environ['HOME'], 'stall-entered'), 'w').close()
      notification = b'{"method":"thread/updated","params":{}}'
      while True:
       c.sendall(bytes([0x81,len(notification)]) + notification)
       __import__('time').sleep(0.05)
     result = {}
     if method == 'thread/list':
      with open(os.path.join(os.environ['HOME'], 'thread-list.jsonl'), 'a') as f: f.write(__import__('json').dumps(message['params'])+'\n')
      expected_cwd = open(os.path.join(os.environ['HOME'], 'expected-cwd')).read().strip()
      matches = message['params'].get('currentAccountOnly') == False and message['params'].get('cwd') == expected_cwd and message['params'].get('sourceKinds') == ['cli', 'vscode']
      thread_id = '00000000-0000-4000-8000-000000000001'
      if os.path.exists(os.path.join(os.environ['HOME'], 'bad-thread-id')): thread_id = '--dangerously-bypass-approvals-and-sandbox'
      data = [{'id': thread_id, 'path': os.path.join(os.environ['HOME'], '.codex', 'sessions', 'resume-last.jsonl')}] if matches else []
      result = {'data': data, 'nextCursor': None}
     if method == 'thread/loaded/list': result = {'data': (['title-thread', 'blank-thread'] if os.path.exists(os.path.join(os.environ['HOME'], 'title-state')) else ['blank-thread']), 'nextCursor': None}
     if method == 'thread/read' and message['params']['threadId'] == 'title-thread':
      state = open(os.path.join(os.environ['HOME'], 'title-state')).read().strip()
      result = {'thread': {'id': 'title-thread', 'threadSource': 'thread_title', 'ephemeral': True, 'status': {'type': state}, 'path': None}}
     if method == 'thread/read' and message['params']['threadId'] != 'title-thread':
      rollout_path = os.path.join(os.environ['CODEX_HOME'], 'sessions', 'blank.jsonl')
      if message['params']['includeTurns']:
       open(rollout_path, 'w').write('saved thread')
       reply = __import__('json').dumps({'id': message['id'], 'error': {'code': -32601, 'message': 'list_turns unsupported'}}).encode()
       c.sendall(bytes([0x81,len(reply)]) + reply)
       continue
      result = {'thread': {'id': 'blank-thread', 'ephemeral': False, 'status': {'type': 'idle'}, 'path': rollout_path}}
     reply = __import__('json').dumps({'id': message['id'], 'result': result}).encode()
     if len(reply) >= 126:
      c.sendall(bytes([0x81, 126]) + len(reply).to_bytes(2,'big') + reply)
      continue
     c.sendall(bytes([0x81,len(reply)]) + reply)
   c.close()
  except (InterruptedError, OSError): pass
if args and args[0] == '--remote':
 with open(os.path.join(os.environ['HOME'],'tui.log'),'w') as f: f.write(' '.join(args))
 sys.exit(0)
sys.exit(2)
"##).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(home.join("next-account"), "b").unwrap();
    ok(home, &["account", "codex-daemon", "login", "b"]);
    let mut server = Server(
        cmd(home, &["account", "codex-daemon", "serve"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let socket = home.join(".config/aifuel/accounts/codex-daemon/control.sock");
    let until = Instant::now() + Duration::from_secs(15);
    while !socket.exists() {
        assert!(Instant::now() < until, "server did not start");
        thread::sleep(Duration::from_millis(25));
    }
    loop {
        let started = ok(home, &["account", "codex-daemon", "status"]);
        if started.contains("server-ready") {
            break;
        }
        assert!(Instant::now() < until, "server not ready: {started}");
        thread::sleep(Duration::from_millis(25));
    }
    let failed = cmd(home, &["account", "switch", "codex", "a"])
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert_eq!(
        fs::read_to_string(home.join(".codex/auth.json")).unwrap(),
        auth("b", "default-b")
    );
    fs::write(home.join("next-account"), "a").unwrap();
    ok(home, &["account", "codex-daemon", "login", "a"]);
    ok(home, &["account", "codex-daemon", "run"]);
    fs::write(home.join("title-state"), "active").unwrap();
    let title = cmd(home, &["account", "switch", "codex", "a"])
        .output()
        .unwrap();
    assert!(!title.status.success());
    assert!(String::from_utf8_lossy(&title.stderr).contains("generating a thread title"));
    fs::write(home.join("title-state"), "idle").unwrap();
    let lock = fs::OpenOptions::new()
        .write(true)
        .open(home.join(".config/aifuel/accounts/codex-daemon/switch.lock"))
        .unwrap();
    fs4::FileExt::lock(&lock).unwrap();
    let mut control = UnixStream::connect(&socket).unwrap();
    writeln!(control, "CHECK a").unwrap();
    let mut response = String::new();
    BufReader::new(control).read_line(&mut response).unwrap();
    assert_eq!(response.trim(), "OK");
    drop(lock);
    thread::sleep(Duration::from_millis(1400));
    ok(home, &["account", "switch", "codex", "a"]);
    fs::remove_file(home.join("title-state")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let status = ok(home, &["account", "codex-daemon", "status"]);
        if status.contains("server-ready") && status.contains("\"a\"") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "first switch did not complete: {status}"
        );
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        fs::read_to_string(home.join(".codex/sessions/blank.jsonl")).unwrap(),
        "saved thread"
    );
    let project_path = home.join("project");
    fs::create_dir_all(&project_path).unwrap();
    let project_args = home.join(".").join("project");
    let expected_cwd = fs::canonicalize(&project_path).unwrap();
    fs::write(
        home.join(".codex/sessions/resume-last.jsonl"),
        "saved conversation from the previous Codex account",
    )
    .unwrap();
    let project = project_args.to_str().unwrap();
    fs::write(home.join("expected-cwd"), expected_cwd.to_str().unwrap()).unwrap();
    ok(
        home,
        &[
            "account",
            "codex-daemon",
            "run",
            "--cd",
            project,
            "--model",
            "gpt-5.4",
            "--no-alt-screen",
            "resume",
            "--last",
        ],
    );
    let tui_args = fs::read_to_string(home.join("tui.log")).unwrap();
    assert!(tui_args.contains("resume 00000000-0000-4000-8000-000000000001"));
    assert!(!tui_args.contains("--last"));
    let list_params: serde_json::Value = serde_json::from_str(
        fs::read_to_string(home.join("thread-list.jsonl"))
            .unwrap()
            .lines()
            .last()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(list_params["currentAccountOnly"], false);
    assert_eq!(list_params["cwd"], expected_cwd.to_str().unwrap());
    assert_eq!(
        list_params["sourceKinds"],
        serde_json::json!(["cli", "vscode"])
    );
    let mut resume_from_cwd = cmd(
        home,
        &[
            "account",
            "codex-daemon",
            "run",
            "--no-alt-screen",
            "resume",
            "--last",
        ],
    );
    resume_from_cwd.current_dir(&project_path);
    let resumed = resume_from_cwd.output().unwrap();
    assert!(
        resumed.status.success(),
        "resume from the current directory failed: {}",
        String::from_utf8_lossy(&resumed.stderr)
    );
    let tui_args = fs::read_to_string(home.join("tui.log")).unwrap();
    assert!(tui_args.contains("--cd "));
    assert!(tui_args.contains(expected_cwd.to_str().unwrap()));
    assert!(tui_args.contains("resume 00000000-0000-4000-8000-000000000001"));
    let list_params: serde_json::Value = serde_json::from_str(
        fs::read_to_string(home.join("thread-list.jsonl"))
            .unwrap()
            .lines()
            .last()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(list_params["cwd"], expected_cwd.to_str().unwrap());
    let after_prompt_path = home.join("after-prompt-project");
    fs::create_dir_all(&after_prompt_path).unwrap();
    let expected_after_prompt_cwd = fs::canonicalize(&after_prompt_path).unwrap();
    fs::write(
        home.join("expected-cwd"),
        expected_after_prompt_cwd.to_str().unwrap(),
    )
    .unwrap();
    ok(
        home,
        &[
            "account",
            "codex-daemon",
            "run",
            "resume",
            "--last",
            "continue the previous conversation",
            "--cd",
            after_prompt_path.to_str().unwrap(),
        ],
    );
    let tui_args = fs::read_to_string(home.join("tui.log")).unwrap();
    assert!(tui_args.contains("resume 00000000-0000-4000-8000-000000000001"));
    assert!(tui_args.contains("continue the previous conversation"));
    assert!(tui_args.contains(expected_after_prompt_cwd.to_str().unwrap()));
    let list_params: serde_json::Value = serde_json::from_str(
        fs::read_to_string(home.join("thread-list.jsonl"))
            .unwrap()
            .lines()
            .last()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        list_params["cwd"],
        expected_after_prompt_cwd.to_str().unwrap()
    );
    let other_project = home.join("other-project");
    fs::create_dir_all(&other_project).unwrap();
    let other_project = other_project.to_str().unwrap();
    ok(
        home,
        &[
            "account",
            "codex-daemon",
            "run",
            "--cd",
            other_project,
            "resume",
            "--last",
        ],
    );
    let tui_args = fs::read_to_string(home.join("tui.log")).unwrap();
    assert!(tui_args.contains("resume --last"));
    assert!(!tui_args.contains("00000000-0000-4000-8000-000000000001"));
    let list_params: serde_json::Value = serde_json::from_str(
        fs::read_to_string(home.join("thread-list.jsonl"))
            .unwrap()
            .lines()
            .last()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(list_params["cwd"], other_project);
    let tui_args_before_invalid_id = fs::read_to_string(home.join("tui.log")).unwrap();
    fs::write(home.join("expected-cwd"), expected_cwd.to_str().unwrap()).unwrap();
    fs::write(home.join("bad-thread-id"), "").unwrap();
    let invalid_thread = cmd(
        home,
        &[
            "account",
            "codex-daemon",
            "run",
            "--cd",
            project,
            "resume",
            "--last",
        ],
    )
    .output()
    .unwrap();
    assert!(!invalid_thread.status.success());
    assert!(String::from_utf8_lossy(&invalid_thread.stderr).contains("invalid thread ID"));
    assert_eq!(
        fs::read_to_string(home.join("tui.log")).unwrap(),
        tui_args_before_invalid_id
    );
    assert_eq!(
        fs::read_to_string(home.join("server.log")).unwrap(),
        "b\na\n"
    );
    let sqlite_homes = fs::read_to_string(home.join("sqlite.log")).unwrap();
    assert!(
        sqlite_homes
            .lines()
            .all(|path| path == home.join(".codex").to_str().unwrap())
    );
    assert!(
        fs::read_to_string(home.join("tui.log"))
            .unwrap()
            .contains("--remote unix://")
    );
    assert!(
        fs::read_to_string(home.join("tui.log"))
            .unwrap()
            .contains("--cd")
    );
    let homes = fs::read_dir(home.join(".config/aifuel/accounts/codex-daemon/logins")).unwrap();
    let isolated = homes
        .flatten()
        .map(|entry| fs::read_to_string(entry.path().join("auth.json")).unwrap())
        .find(|auth| auth.contains("fresh-a"))
        .unwrap();
    assert!(isolated.contains("fresh-a"));
    assert!(!isolated.contains("default-a"));
    fs::write(home.join("delay-drain"), "").unwrap();
    let pending = cmd(home, &["account", "switch", "codex", "b"])
        .output()
        .unwrap();
    assert!(pending.status.success());
    assert!(
        String::from_utf8_lossy(&pending.stdout)
            .to_lowercase()
            .contains("pending")
    );
    let status = ok(home, &["account", "codex-daemon", "status"]);
    assert!(status.contains("pending"));
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let status = ok(home, &["account", "codex-daemon", "status"]);
        if status.contains("server-ready") && status.contains("\"b\"") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "pending switch did not complete: {status}"
        );
        thread::sleep(Duration::from_millis(50));
    }
    fs::remove_file(home.join("delay-drain")).unwrap();
    ok(home, &["account", "switch", "codex", "a"]);
    fs::write(home.join("fail-all-restarts"), "").unwrap();
    let failed = cmd(home, &["account", "switch", "codex", "b"])
        .output()
        .unwrap();
    assert!(
        !failed.status.success(),
        "failed startup must not report success"
    );
    thread::sleep(Duration::from_millis(1400));
    assert!(
        server.0.try_wait().unwrap().is_none(),
        "daemon exited with no backend"
    );
    assert!(ok(home, &["account", "codex-daemon", "status"]).contains("recovery-pending"));
    for id in ["a", "b"] {
        let removed = cmd(home, &["account", "remove", "codex", id])
            .output()
            .unwrap();
        assert!(
            !removed.status.success(),
            "remove during recovery unexpectedly succeeded"
        );
    }
    let run = cmd(home, &["account", "codex-daemon", "run"])
        .output()
        .unwrap();
    assert!(
        !run.status.success(),
        "run must fail while the backend is absent"
    );
    fs::remove_file(home.join("fail-all-restarts")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let status = ok(home, &["account", "codex-daemon", "status"]);
        if status.contains("server-ready") && status.contains("\"a\"") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "daemon did not recover: {status}"
        );
        thread::sleep(Duration::from_millis(50));
    }
    fs::write(home.join("fail-b-slow"), "").unwrap();
    let pending = cmd(home, &["account", "switch", "codex", "b"])
        .output()
        .unwrap();
    assert!(pending.status.success());
    assert!(
        String::from_utf8_lossy(&pending.stdout)
            .to_lowercase()
            .contains("pending")
    );
    for id in ["a", "b"] {
        let renamed = cmd(home, &["account", "rename", "codex", id, "blocked"])
            .output()
            .unwrap();
        assert!(
            !renamed.status.success(),
            "rename during pending unexpectedly succeeded"
        );
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let status = ok(home, &["account", "codex-daemon", "status"]);
        if status.contains("server-ready") && status.contains("\"a\"") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "delayed failure did not recover: {status}"
        );
        thread::sleep(Duration::from_millis(50));
    }
    assert!(
        fs::read_to_string(home.join(".codex/auth.json"))
            .unwrap()
            .contains("default-a")
    );
    fs::remove_file(home.join("fail-b-slow")).unwrap();
    ok(home, &["account", "codex-daemon", "run"]);
    let refused = cmd(home, &["account", "remove", "codex", "a"])
        .output()
        .unwrap();
    assert!(!refused.status.success());
    let login_dir = home.join(".config/aifuel/accounts/codex-daemon/logins");
    let login_b = fs::read_dir(&login_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path().join("auth.json"))
        .find(|path| fs::read_to_string(path).unwrap().contains("fresh-b"))
        .unwrap();
    let credential = fs::read(&login_b).unwrap();
    let removed = ok(home, &["account", "remove", "codex", "b"]);
    assert!(removed.contains("remains on disk"));
    assert_eq!(fs::read(&login_b).unwrap(), credential);
    fs::write(home.join("stall-inspection"), "").unwrap();
    let stalled = cmd(home, &["account", "switch", "codex", "a"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !home.join("stall-entered").exists() {
        assert!(
            Instant::now() < deadline,
            "stalled inspection did not begin"
        );
        thread::sleep(Duration::from_millis(20));
    }
    let start = Instant::now();
    ok(home, &["account", "codex-daemon", "stop"]);
    assert!(
        start.elapsed() < Duration::from_secs(6),
        "stop blocked behind notifications"
    );
    let failed = stalled.wait_with_output().unwrap();
    assert!(!failed.status.success());
    fs::remove_file(home.join("stall-inspection")).unwrap();
    assert!(server.0.wait().unwrap().success());
    assert!(ok(home, &["account", "codex-daemon", "status"]).contains("stopped"));
    fs::write(home.join(".codex/auth.json"), auth("b", "default-b")).unwrap();
    ok(home, &["account", "add", "codex", "--id", "renamed-b"]);
    let reused = ok(home, &["account", "codex-daemon", "login", "renamed-b"]);
    assert!(reused.contains("reusing it"));
    assert_eq!(fs::read(&login_b).unwrap(), credential);
    let mut restarted = Server(
        cmd(home, &["account", "codex-daemon", "serve"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let status = ok(home, &["account", "codex-daemon", "status"]);
        if status.contains("server-ready") && status.contains("renamed-b") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "server did not reuse login: {status}"
        );
        thread::sleep(Duration::from_millis(50));
    }
    fs::write(home.join("hang-a-start"), "").unwrap();
    let pending = cmd(home, &["account", "switch", "codex", "a"])
        .output()
        .unwrap();
    assert!(pending.status.success());
    assert!(
        String::from_utf8_lossy(&pending.stdout)
            .to_lowercase()
            .contains("pending")
    );
    let pid: u32 = fs::read_to_string(home.join("hung-target-pid"))
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        unsafe { nix::libc::kill(restarted.0.id() as i32, nix::libc::SIGTERM) },
        0
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while restarted.0.try_wait().unwrap().is_none() {
        assert!(
            Instant::now() < deadline,
            "SIGTERM did not stop stuck startup"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "startup child was not reaped"
    );
    assert!(ok(home, &["account", "codex-daemon", "status"]).contains("stopped"));
}

#[test]
fn stuck_startup_allows_status_switch_rejection_and_stop() {
    let dir = TestDirectory::new("stuck");
    let home = dir.path();
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::create_dir_all(home.join("bin")).unwrap();
    fs::write(home.join(".codex/auth.json"), auth("a", "default-a")).unwrap();
    ok(home, &["account", "add", "codex", "--id", "a"]);
    fs::write(home.join(".codex/auth.json"), auth("b", "default-b")).unwrap();
    ok(home, &["account", "add", "codex", "--id", "b"]);
    fs::write(home.join(".codex/auth.json"), auth("a", "default-a")).unwrap();
    let fake = home.join("bin/codex");
    fs::write(
        &fake,
        r##"#!/usr/bin/python3
import os, sys, json, time
args = sys.argv[1:]
if args == ['--version']:
 print('codex-cli 0.174.0'); sys.exit(0)
if args[-1:] == ['login']:
 with open(os.path.join(os.environ['CODEX_HOME'], 'auth.json'), 'w') as f:
  json.dump({'tokens':{'account_id':'a','access_token':'fake','refresh_token':'fake'}}, f)
 sys.exit(0)
if args[:1] == ['app-server']:
 open(os.path.join(os.environ['HOME'], 'startup-pid'), 'w').write(str(os.getpid()))
 while True: time.sleep(1)
"##,
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
    ok(home, &["account", "codex-daemon", "login", "a"]);
    let mut server = Server(
        cmd(home, &["account", "codex-daemon", "serve"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while !home.join("startup-pid").exists() {
        assert!(Instant::now() < deadline, "startup did not begin");
        thread::sleep(Duration::from_millis(20));
    }
    let pid: u32 = loop {
        if let Ok(pid) = fs::read_to_string(home.join("startup-pid"))
            .unwrap_or_default()
            .parse()
        {
            break pid;
        }
        assert!(Instant::now() < deadline, "startup pid was not written");
        thread::sleep(Duration::from_millis(20));
    };
    struct Cleanup(std::os::fd::OwnedFd);
    impl Cleanup {
        fn new(pid: u32, parent: u32) -> Self {
            use std::os::fd::FromRawFd;
            let fd = unsafe { nix::libc::syscall(nix::libc::SYS_pidfd_open, pid, 0) };
            assert!(
                fd >= 0,
                "pidfd_open failed: {}",
                std::io::Error::last_os_error()
            );
            let fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd as i32) };
            let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
            let ppid: u32 = stat
                .rsplit_once(')')
                .unwrap()
                .1
                .split_whitespace()
                .nth(1)
                .unwrap()
                .parse()
                .unwrap();
            assert_eq!(
                ppid, parent,
                "startup process is not the test supervisor's child"
            );
            Self(fd)
        }
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            use std::os::fd::AsRawFd;
            unsafe {
                nix::libc::syscall(
                    nix::libc::SYS_pidfd_send_signal,
                    self.0.as_raw_fd(),
                    nix::libc::SIGKILL,
                    std::ptr::null::<nix::libc::siginfo_t>(),
                    0,
                )
            };
        }
    }
    let _cleanup = Cleanup::new(pid, server.0.id());
    assert!(ok(home, &["account", "codex-daemon", "status"]).contains("starting"));
    let start = Instant::now();
    let switch = cmd(home, &["account", "switch", "codex", "a"])
        .output()
        .unwrap();
    assert!(!switch.status.success());
    assert!(start.elapsed() < Duration::from_secs(5));
    let start = Instant::now();
    assert!(ok(home, &["account", "codex-daemon", "stop"]).contains("Stopping"));
    while server.0.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < Duration::from_secs(5), "stop hung");
        thread::sleep(Duration::from_millis(20));
    }
    assert!(ok(home, &["account", "codex-daemon", "status"]).contains("stopped"));
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "startup child was not reaped"
    );
    fs::remove_file(home.join("startup-pid")).unwrap();
    let mut crashed = Server(
        cmd(home, &["account", "codex-daemon", "serve"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while !home.join("startup-pid").exists() {
        assert!(Instant::now() < deadline, "second startup did not begin");
        thread::sleep(Duration::from_millis(20));
    }
    let orphan: u32 = loop {
        if let Ok(pid) = fs::read_to_string(home.join("startup-pid"))
            .unwrap_or_default()
            .parse()
        {
            break pid;
        }
        assert!(Instant::now() < deadline, "startup pid was not written");
        thread::sleep(Duration::from_millis(20));
    };
    let _orphan_cleanup = Cleanup::new(orphan, crashed.0.id());
    crashed.0.kill().unwrap();
    crashed.0.wait().unwrap();
    assert!(ok(home, &["account", "codex-daemon", "status"]).contains("\"recoveryRequired\":true"));
    let registry_path = home.join(".config/aifuel/accounts.json");
    let registry_before = fs::read(&registry_path).unwrap();
    let auth_before = fs::read(home.join(".codex/auth.json")).unwrap();
    let control = home.join(".config/aifuel/accounts/codex-daemon/control.sock");
    for missing_control in [false, true] {
        if missing_control {
            fs::remove_file(&control).unwrap();
        }
        for args in [
            vec!["account", "switch", "codex", "b"],
            vec!["account", "remove", "codex", "b"],
        ] {
            let output = cmd(home, &args).output().unwrap();
            assert!(!output.status.success(), "{args:?} unexpectedly succeeded");
            assert!(String::from_utf8_lossy(&output.stderr).contains("recovery"));
            assert_eq!(fs::read(&registry_path).unwrap(), registry_before);
            assert_eq!(
                fs::read(home.join(".codex/auth.json")).unwrap(),
                auth_before
            );
        }
    }
    let recovery = cmd(home, &["account", "codex-daemon", "serve"])
        .output()
        .unwrap();
    assert!(!recovery.status.success());
    assert!(String::from_utf8_lossy(&recovery.stderr).contains("startup recovery required"));
    assert_eq!(
        fs::read_to_string(home.join("startup-pid")).unwrap(),
        orphan.to_string()
    );
}

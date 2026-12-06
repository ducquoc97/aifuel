use super::*;

enum LatestThreadLookupError {
    Switch(String),
    History(String),
}

fn latest_thread_candidate_with_switch_lock(
    store: &Store,
    cwd: &Path,
    use_state_db_only: bool,
    deadline: Instant,
) -> Result<Option<threads::ThreadCandidate>, LatestThreadLookupError> {
    let switch_lock = startup::try_switch_lock(store)
        .map_err(LatestThreadLookupError::Switch)?
        .ok_or_else(|| {
            LatestThreadLookupError::Switch(
                "a Codex account switch is in progress; retry resume after it finishes".into(),
            )
        })?;
    let result =
        threads::latest_thread_candidate(&backend(store), cwd, use_state_db_only, deadline)
            .map_err(LatestThreadLookupError::History);
    drop(switch_lock);
    result
}

fn lookup_error_message(error: LatestThreadLookupError) -> String {
    match error {
        LatestThreadLookupError::Switch(error) => error,
        LatestThreadLookupError::History(error) => format!(
            "could not resolve the latest Codex conversation; retry when the managed server is ready: {error}"
        ),
    }
}

pub(super) fn run_tui(store: &Store, args: &[String]) -> Result<u8, String> {
    let mut args = args.to_vec();
    let resume = arguments::resume_last(&args);
    let has_explicit_cwd = args.iter().any(|arg| {
        arg == "-C"
            || arg == "--cd"
            || arg.starts_with("--cd=")
            || (arg.starts_with("-C") && arg.len() > 2)
    });
    let needs_current_dir = !has_explicit_cwd
        || resume
            .as_ref()
            .is_some_and(|resume| resume.cwd.as_deref().is_none_or(|cwd| !cwd.is_absolute()));
    let current_dir = needs_current_dir
        .then(std::env::current_dir)
        .transpose()
        .map_err(|e| format!("could not determine current directory: {e}"))?;
    let resume_cwd = resume
        .as_ref()
        .map(|resume| arguments::resolve_resume_cwd(resume.cwd.clone(), current_dir.as_deref()))
        .transpose()?;
    if !send_tui_request(store, "PING")? {
        return Err("start `aifuel account codex-daemon serve` first".into());
    }
    if let (Some(resume), Some(cwd)) = (resume, resume_cwd) {
        let history_deadline = Instant::now() + Duration::from_secs(3);
        let database_candidate =
            match latest_thread_candidate_with_switch_lock(store, &cwd, true, history_deadline) {
                Ok(candidate) => candidate,
                Err(LatestThreadLookupError::Switch(error)) => return Err(error),
                Err(LatestThreadLookupError::History(_)) => None,
            };
        let candidate = if database_candidate
            .as_ref()
            .is_some_and(|candidate| threads::rollout_exists(&candidate.rollout))
        {
            database_candidate
        } else {
            latest_thread_candidate_with_switch_lock(store, &cwd, false, history_deadline)
                .map_err(lookup_error_message)?
                .filter(|candidate| threads::rollout_exists(&candidate.rollout))
        };
        if let Some(candidate) = candidate {
            resume.replace_with_thread_id(&mut args, candidate.id);
        }
    }
    let remote = format!("unix://{}", endpoint(store).display());
    let mut command = Command::new(binary()?);
    command.arg("--remote").arg(remote);
    if !has_explicit_cwd {
        command
            .arg("--cd")
            .arg(current_dir.ok_or("could not determine current directory")?);
    }
    let status = command
        .args(args)
        .status()
        .map_err(|e| format!("could not start codex: {e}"))?;
    Ok(status.code().unwrap_or(1).clamp(0, 255) as u8)
}

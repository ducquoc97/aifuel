use super::*;

pub(super) fn run_tui(store: &Store, args: &[String]) -> Result<u8, String> {
    let mut args = args.to_vec();
    let resume = arguments::resume_last(&args);
    let switch_lock = if resume.is_some() {
        Some(
            startup::try_switch_lock(store)?
                .ok_or("a Codex account switch is in progress; retry resume after it finishes")?,
        )
    } else {
        None
    };
    if !send(store, "PING")? {
        return Err("start `aifuel account codex-daemon serve` first".into());
    }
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
    if let Some(resume) = resume {
        let cwd = arguments::resolve_resume_cwd(resume.cwd.clone(), current_dir.as_deref())?;
        let thread_id = threads::latest_thread(&backend(store), &cwd).map_err(|error| {
            format!(
                "could not resolve the latest Codex conversation; retry when the managed server is ready: {error}"
            )
        })?;
        if let Some(thread_id) = thread_id {
            resume.replace_with_thread_id(&mut args, thread_id);
        }
    }
    drop(switch_lock);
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

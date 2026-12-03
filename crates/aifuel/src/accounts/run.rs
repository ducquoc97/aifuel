//! `aifuel account run`: run a harness against one account's profile.

use super::cli::next_value;
use super::ops::link_shared;
use super::spec::Provider;
use super::store::{Account, Store};
use std::process::Command;

struct Request {
    id: Option<String>,
    auto: bool,
    provider: Option<Provider>,
    command: Vec<String>,
}

pub fn command(args: &[String]) -> Result<u8, String> {
    let request = parse(args)?;
    let store = Store::from_environment()?;
    let provider = request.provider.or_else(|| provider_of(&request.command));
    let account = resolve(&store, &request, provider)?;
    launch(&store, &account, &request.command)
}

fn parse(args: &[String]) -> Result<Request, String> {
    let split = args
        .iter()
        .position(|arg| arg == "--")
        .ok_or("account run needs `-- COMMAND [ARGS...]` after its options")?;
    let command = args[split + 1..].to_vec();
    if command.is_empty() {
        return Err("account run needs a command after `--`".to_owned());
    }
    let mut request = Request {
        id: None,
        auto: false,
        provider: None,
        command,
    };
    let options = &args[..split];
    let mut index = 0;
    while index < options.len() {
        match options[index].as_str() {
            "--auto" => request.auto = true,
            "--provider" => {
                request.provider = Some(Provider::parse(&next_value(options, &mut index, "--provider")?)?);
            }
            id if !id.starts_with('-') && request.id.is_none() => request.id = Some(id.to_owned()),
            other => return Err(format!("unknown argument {other:?} for account run")),
        }
        index += 1;
    }
    if request.id.is_none() == !request.auto {
        return Err("account run takes exactly one of an account id or --auto".to_owned());
    }
    Ok(request)
}

/// The harness named by the command, when it is one we manage.
fn provider_of(command: &[String]) -> Option<Provider> {
    let program = std::path::Path::new(&command[0]).file_name()?.to_str()?;
    Provider::parse(program).ok()
}

fn resolve(store: &Store, request: &Request, provider: Option<Provider>) -> Result<Account, String> {
    let accounts = store.load()?.accounts;
    let Some(id) = &request.id else {
        return Err("--auto is not available yet".to_owned());
    };
    let mut matches = accounts
        .into_iter()
        .filter(|account| &account.id == id && provider.is_none_or(|p| p == account.provider));
    match (matches.next(), matches.next()) {
        (Some(account), None) => Ok(account),
        (None, _) => Err(format!("no account {id:?}; see `aifuel account list`")),
        _ => Err(format!("account id {id:?} exists for both providers; pass --provider")),
    }
}

fn launch(store: &Store, account: &Account, command: &[String]) -> Result<u8, String> {
    let provider = account.provider;
    let spec = provider.spec();
    if store.active(provider)?.is_some_and(|active| active.id == account.id) {
        return Err(format!(
            "{} is the default {} login: a second session would race it on the rotating refresh token. \
             Run the plain command, or `aifuel account switch {} <other>` first.",
            account.label,
            provider.as_str(),
            provider.as_str()
        ));
    }
    let dir = store.profile_dir(provider, &account.id);
    link_shared(spec, store.home(), &dir)?;
    let status = Command::new(&command[0])
        .args(&command[1..])
        .env(spec.env_var, &dir)
        .status()
        .map_err(|error| format!("could not start {}: {error}", command[0]))?;
    Ok(status.code().unwrap_or(1).clamp(0, 255) as u8)
}

#[cfg(test)]
pub(super) fn launch_for_test(store: &Store, id: &str, command: &[&str]) -> Result<u8, String> {
    let account = store
        .load()?
        .accounts
        .into_iter()
        .find(|account| account.id == id)
        .ok_or("no such account")?;
    let command: Vec<String> = command.iter().map(|part| (*part).to_owned()).collect();
    launch(store, &account, &command)
}

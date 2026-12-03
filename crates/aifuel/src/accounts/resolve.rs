//! Forgiving lookup: find an account by id with or without its provider,
//! rename one, and suggest the nearest valid word when input is mistyped.

use super::spec::Provider;
use super::store::{Account, Store, validate_id};
use std::fs;

/// The option nearest to `input`, when one is plausibly what was meant.
pub fn closest<'a>(input: &str, options: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let input = input.to_ascii_lowercase();
    let limit = (input.chars().count() / 3).max(2);
    options
        .into_iter()
        .map(|option| (distance(&input, option), option))
        .filter(|(distance, option)| {
            *distance <= limit
                || (input.len() >= 2 && (option.starts_with(&input) || input.starts_with(option)))
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, option)| option)
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let substitute = previous + usize::from(ca != *cb);
            previous = row[j + 1];
            row[j + 1] = substitute.min(row[j] + 1).min(row[j + 1] + 1);
        }
    }
    row[b.len()]
}

impl Store {
    /// The account called `id`. Without `provider`, the id must be unique
    /// across providers.
    pub fn resolve(&self, provider: Option<Provider>, id: &str) -> Result<Account, String> {
        let accounts = self.load()?.accounts;
        let wanted = id.to_ascii_lowercase();
        let hits: Vec<&Account> = accounts
            .iter()
            .filter(|account| {
                account.id == wanted && provider.is_none_or(|p| account.provider == p)
            })
            .collect();
        match hits.as_slice() {
            [only] => Ok((*only).clone()),
            [] => Err(not_found(&accounts, provider, id)),
            many => {
                let names: Vec<&str> = many.iter().map(|a| a.provider.as_str()).collect();
                Err(format!(
                    "{id:?} exists under {}; name the provider, e.g. `aifuel account <command> {} {id}`",
                    names.join(" and "),
                    names[0]
                ))
            }
        }
    }

    /// Give an account a new id, moving its profile directory. The caller
    /// holds the lock.
    pub fn rename(
        &self,
        provider: Option<Provider>,
        old: &str,
        new: &str,
    ) -> Result<Account, String> {
        let account = self.resolve(provider, old)?;
        let new = validate_id(&new.to_ascii_lowercase())?;
        if new == account.id {
            return Err(format!("the account is already called {new:?}"));
        }
        let mut index = self.load()?;
        if index
            .accounts
            .iter()
            .any(|other| other.provider == account.provider && other.id == new)
        {
            return Err(format!(
                "{} account id {new:?} is already in use",
                account.provider.as_str()
            ));
        }
        let from = self.profile_dir(account.provider, &account.id);
        let to = self.profile_dir(account.provider, &new);
        if from.exists() {
            fs::rename(&from, &to)
                .map_err(|error| format!("could not move {}: {error}", from.display()))?;
        }
        let entry = index
            .accounts
            .iter_mut()
            .find(|other| other.provider == account.provider && other.id == account.id)
            .expect("resolved account is in the index");
        entry.id = new.clone();
        let renamed = entry.clone();
        if let Some(pool) = index
            .settings
            .auto
            .get_mut(&account.provider)
            .and_then(|rotation| rotation.pool.as_mut())
        {
            for member in pool.iter_mut().filter(|member| **member == account.id) {
                member.clone_from(&new);
            }
        }
        if let Err(error) = self.save(&index) {
            let _ = fs::rename(&to, &from);
            return Err(error);
        }
        Ok(renamed)
    }
}

fn not_found(accounts: &[Account], provider: Option<Provider>, id: &str) -> String {
    let scope = provider.map_or(String::new(), |p| format!("{} ", p.as_str()));
    let mut message = format!("no {scope}account {id:?}");
    let in_scope = |account: &&Account| provider.is_none_or(|p| account.provider == p);
    let wanted = id.to_ascii_lowercase();
    if let Some(other) = accounts.iter().find(|account| account.id == wanted) {
        message.push_str(&format!(
            "; {id:?} is a {} account, so pass `{} {id}`",
            other.provider.as_str(),
            other.provider.as_str()
        ));
        return message;
    }
    if let Some(near) = closest(id, accounts.iter().filter(in_scope).map(|a| a.id.as_str())) {
        message.push_str(&format!("; did you mean {near:?}?"));
    }
    let ids: Vec<String> = accounts
        .iter()
        .filter(in_scope)
        .map(|a| format!("{} ({})", a.id, a.provider.as_str()))
        .collect();
    if ids.is_empty() {
        message.push_str("; none registered yet, try `aifuel account add claude`");
    } else {
        message.push_str(&format!("\nregistered: {}", ids.join(", ")));
    }
    message
}

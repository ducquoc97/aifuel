//! `aifuel models refresh [--integration <id>] [--json]` and
//! `aifuel models import [url|file] [--json]`: discover the latest models
//! per integration into the gateway's model cache. Metadata reads only.

use crate::gateway::{self, RefreshResult};

pub fn run(args: &[String]) -> Result<u8, String> {
    if args.is_empty() || args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print!("{HELP}");
        return Ok(0);
    }
    let mut json = false;
    let mut integration = None;
    let mut source = None;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--json" => json = true,
            "--integration" => {
                integration = Some(crate::run_cli::next_value(
                    args,
                    &mut index,
                    "--integration",
                )?)
            }
            other if args[0] == "import" && !other.starts_with("--") && source.is_none() => {
                source = Some(other.to_owned())
            }
            other => return Err(format!("unknown argument {other:?} for models {}", args[0])),
        }
        index += 1;
    }
    let results = match args[0].as_str() {
        "refresh" => gateway::refresh_models(integration.as_deref())?,
        "import" => gateway::import_models(source.as_deref())?,
        other => {
            return Err(format!(
                "unknown models command {other:?}; use refresh or import"
            ));
        }
    };
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({"results": results}))
                .map_err(|error| format!("could not encode results: {error}"))?
        );
    } else {
        print!("{}", render(&results));
    }
    let all_failed = !results.is_empty() && results.iter().all(|r| r.error.is_some());
    Ok(u8::from(all_failed || results.is_empty()))
}

fn render(results: &[RefreshResult]) -> String {
    if results.is_empty() {
        return "No integration has a model source to refresh.\n".to_owned();
    }
    let mut out = String::new();
    for result in results {
        match &result.error {
            None => out.push_str(&format!(
                "ok    {} - {} models\n",
                result.integration, result.count
            )),
            Some(error) => out.push_str(&format!("FAIL  {} - {error}\n", result.integration)),
        }
    }
    out
}

const HELP: &str = "usage: aifuel models <command>

  refresh [--integration <id>] [--json]   re-discover each integration's models
  import [url|file] [--json]              seed API-key integrations from a models.dev api.json
                                          (default https://models.dev/api.json)

Only list endpoints and local catalogs are read; no prompt is ever sent. Results
are cached (24h TTL) and sit between the built-in list and gateway.json `models`.
";

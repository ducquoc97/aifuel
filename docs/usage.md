# Usage guide

Details that the README leaves out. Run `aifuel --help` for the full flag list.

## Running prompts

```bash
aifuel run --provider codex --model gpt-5-codex --prompt "Explain Rust ownership"
```

Integration IDs (`--provider` is an alias for `--integration`) are `claude`, `codex`, `copilot`, `antigravity`, `devin`, `opencode`, `cursor`, `ollama:local`, `lmstudio:local`, and the API-key integrations `openai:api-key`, `openrouter:api-key`, `anthropic:api-key`, `cerebras:api-key`, `cohere:api-key`, `deepinfra:api-key`, `deepseek:api-key`, `fireworks:api-key`, `groq:api-key`, `huggingface:api-key`, `mistral:api-key`, `moonshot:api-key`, `nvidia:api-key`, `perplexity:api-key`, `siliconflow:api-key`, `together:api-key`, `xai:api-key`, `zai:api-key`.

Each `*:api-key` reads its provider's conventional env var (for example `GROQ_API_KEY` or `ANTHROPIC_API_KEY`, and `HF_TOKEN` for Hugging Face) or a key stored with `aifuel auth set-key`. `anthropic:api-key` speaks the Anthropic Messages API (`x-api-key` auth). The rest are OpenAI-compatible. The `claude-web:web` integration binds a pasted browser session for monitoring only. It is not a run target.

### Options

- `--prompt TEXT` / `--prompt-file PATH`. Omit both to pipe the prompt on stdin.
- `--model ID` / `--effort LEVEL` set an explicit model and effort.
- `--profile NAME` applies a saved profile (`aifuel profile save NAME --provider ID --model ID [--effort LEVEL] [--access MODE] [--timeout SECONDS]`).
- `--account ID` picks an explicit account.
- `--access read-only|workspace-write|full` sets the permission profile (default `read-only`).
- `--working-directory PATH` (or `--cwd`) sets the project directory for the run.
- `--resume SESSION_ID` continues a known session (`session_id` or `local_session_id` from a run's output). Explicit `--model` and `--effort` override stored values.
- `--external-tool NAME` allows one exact gateway tool (repeatable).
- `--output text|json|jsonl` sets the result format (default `text`).
- `--timeout 30s|10m|1h` sets an optional deadline. `0` means none.

### Exit codes

`0` succeeded, `2` request or launch error, `3` provider has no verified agent integration, `4` run failed, `5` timed out.

### Approvals

Permission requests are never auto-approved. A run that asks for one prints the pending request. Answer it with `aifuel approve --run RUN_ID --input INPUT_ID --decision accept|decline|cancel`. Ordinary provider questions are answered interactively during `aifuel run`, or through `answer_input` for runs owned by `aifuel mcp execution`.

## Auto routing

`--provider auto` is a reserved routing alias, never a literal provider id.

- It ranks the discovered providers by the same quota evidence `aifuel --json` shows. Most remaining allowance comes first and the soonest reset breaks ties.
- Next come `*:api-key` integrations whose credential is present (a declared env var or a stored credential). Providers with a documented free tier rank ahead of paid keys.
- Providers with exhausted or unmeasured quota go last.
- It runs the prompt on the best candidate. It starts a new run on the next candidate only when the previous attempt failed before execution. That means a missing integration, a launch or request error, or provider-reported quota exhaustion. A timeout or a mid-run failure ends the chain.
- `--model` narrows the candidates to providers whose cached catalog advertises that model. API-key integrations carry no catalog advertisement.
- `--resume` pins `auto` to the session's owning provider without fallback.
- The `json` and `jsonl` result carries a `routing` object. It lists the ranked candidates, each with its `basis` (`quota`, `free_tier`, `api_key`, or `session`) and, for quota candidates, the measured `remaining_percent`. It also lists every attempt's provider, outcome, and reason.

## Accounts

`aifuel account` manages several Claude Code, Codex, and GitHub Copilot logins, each with its own quota and reset time.

- `account list|add|import|remove`. `import claude FILE` names a loose credential snapshot through the OAuth profile.
- `account switch PROVIDER ID|--best` makes another account the default login. Before switching Claude, stop Claude Code and every other process that can modify its login. Keep them stopped until the switch finishes, and pass `--offline-confirmed`. This flag records your confirmation; AI Fuel cannot verify that other processes have stopped. Managed Codex sessions can reconnect after a switch. Other Codex and Copilot sessions need a restart, then `codex resume --last` continues the Codex conversation.
- `account run ID|--auto -- CMD...` runs one harness under a chosen account (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, or `COPILOT_HOME`) without touching the default login. When that account runs out, Codex is restarted on the best other account with `resume <its own session>` and your options. Claude account runs do not switch accounts automatically. Several runs at once stay separate.
- `account auto` switches the default Codex or Copilot login to the best account when the active one nears its limit. It does not automatically switch the default Claude login.

### Dashboard account switch API

For a Claude switch by account ID, fetch `GET /api/accounts` and copy the chosen account's `id` and opaque `selection` into `POST /api/accounts/switch`. Send `provider: "claude"` and `offline_confirmed: true` in the same JSON body. The confirmation asserts that you stopped Claude Code and every other process that can modify its login. Keep them stopped until the request finishes. AI Fuel cannot verify that the processes have stopped.

The `selection` identifies the account as observed by the running dashboard process. It becomes invalid if the account is replaced or the dashboard process restarts. If a switch is rejected because the selection is missing or stale, fetch the account list and select the account again.

To select the best account instead, send `provider: "claude"`, `best: true`, and `offline_confirmed: true`. Omit `id` and `selection`. The server selects the best account using current quota data.

On Linux, you can launch Codex through a managed app-server so a saved conversation reconnects after an account switch. Set `AIFUEL_CODEX_BIN` to the native Codex executable, then run `aifuel account codex-daemon login ID` for each account. Start the server with `aifuel account codex-daemon serve`, and open each managed session with `aifuel account codex-daemon run`. The dedicated logins require separate authentication. Existing Codex sessions do not attach to the managed server automatically. Background terminals and MCP server state do not survive an app-server restart. If you submit a prompt during a switch, Codex keeps it in the input. Press Enter again when the switch finishes.

Removing a Codex account from AI Fuel leaves its dedicated Codex login and credentials on disk. Adding the same account again reuses that login. Removing the account does not sign it out.

## API-key and session credentials

`aifuel auth set-key` stores an API key. Repeating it builds a key pool that rotates past rate limits. `aifuel auth set-session` stores a browser-session credential for `*:web` integrations. The dashboard's Connect and Credentials pages write the same store.

`aifuel auth set-admin` and `remove-admin` manage the dashboard admin password. It is required before `--host` binds a non-loopback address. Once set, it gates every dashboard page and `/api/*` route behind a sign-in.

### Claude web session

The `claude-web:web` integration monitors a claude.ai browser session. It reads the `five_hour`, `seven_day`, and per-model usage windows through a session credential you paste yourself. `aifuel auth set-session claude-web:web --stdin` accepts a bare session token or a copied `Cookie` header line (sent as `Cookie`, never a Bearer token). You can also export `CLAUDE_WEB_SESSION`. It never executes prompts, so it never appears in `run --provider auto`. Nothing reads a browser profile or an OS keyring.

### Live API-key quota

API-key integrations for OpenRouter (`/key` credits), Z.AI (coding-plan quota windows), DeepSeek, and SiliconFlow (account balance) report live when their key is set. A pinned catalog covers 75 provider IDs and flags documented free tiers (`has_free` and `free_note` in `--json`, `free:` in `aifuel auth list`). Catalog-only entries report as unsupported.

## Gemini CLI removal

Gemini CLI is no longer a built-in integration or MCP Host. When upgrading, remove or update any `providers.json` instances and chains that reference `gemini` or a Gemini instance. An unknown integration reference prevents the provider registry from loading. Update saved profiles and defaults that select Gemini too. AI Fuel leaves existing configuration files untouched. Antigravity and Gemini model IDs offered by other integrations remain available.

## MCP

Three servers, each available over stdio (default) or streamable HTTP.

| Server | Purpose |
|---|---|
| `aifuel mcp` | Read-only status with the `get_status` tool and the `aifuel://status` resource |
| `aifuel mcp execution` | Owns Agent Runs with `list_agents`, `list_models`, `resolve_run`, `start_run`, `resume_session`, `answer_input`, `get_run`, `get_result`, `cancel_run`, `read_events` |
| `aifuel mcp gateway --agent HOST` | Serves your external MCP servers' tools, resources, and prompts to one agent |

Register the status server on any host over stdio.

```json
{ "mcpServers": { "aifuel": { "command": "aifuel", "args": ["mcp"] } } }
```

Permission approvals stay local-only through `aifuel approve`. The execution server cannot grant them. `aifuel runtime` is a JSON-RPC stdio bridge for embedding agent runs in a host process.

### Streamable HTTP

Pass `--http` to any of the three servers to serve remote MCP Hosts over HTTP instead of stdio. The server listens on `/mcp` at `127.0.0.1:8788` by default. `--host` and `--port` override the bind address.

```bash
aifuel mcp --http                              # http://127.0.0.1:8788/mcp
aifuel mcp execution --http --port 8789        # a different port per server
aifuel mcp gateway --agent HOST --http --host 0.0.0.0 --port 8788
```

A remote host then registers the URL directly.

```json
{ "mcpServers": { "aifuel": { "url": "http://127.0.0.1:8788/mcp" } } }
```

Each HTTP session is a full MCP connection (session id via `MCP-Session-Id`, `GET /mcp` for server events, `DELETE /mcp` to end it). The gateway's progress notifications and the execution server's per-connection run ownership behave exactly as over stdio. There is no authentication layer. Binding anything beyond loopback exposes the server's full MCP surface on that interface, and doing so is the operator's responsibility. `aifuel mcp setup` still writes stdio entries into host configs. Configure HTTP entries by URL instead.

### Gateway config

Servers are configured once in `aifuel/mcp.json` in your user config directory (`%APPDATA%/aifuel` on Windows, `~/Library/Application Support/aifuel` on macOS, `$XDG_CONFIG_HOME/aifuel` or `~/.config/aifuel` on Linux).

```json
{
  "servers": {
    "local-docs": { "transport": "stdio", "command": "/absolute/path/to/mcp-server", "args": [] },
    "remote-docs": { "transport": "streamable-http", "url": "https://mcp.deepwiki.com/mcp" }
  },
  "defaults": [],
  "agents": {
    "codex": { "servers": ["remote-docs"] }
  }
}
```

A host with no `agents` entry inherits `defaults`. Manage the catalog without editing JSON.

```bash
aifuel mcp servers list|validate
aifuel mcp servers add SERVER_ID --definition FILE | remove SERVER_ID
aifuel mcp servers select --defaults [SERVER_ID ...] | --agent HOST [SERVER_ID ...] | --agent HOST --inherit
```

Trust rules. Remote endpoints must use HTTPS (plain HTTP only on loopback) and speak MCP 2025-11-25. `bearerTokenEnv` and `secretHeaders` name environment variables only. Values resolve once at startup (a missing or empty value fails that server), are sent only to the configured endpoint, and are never written to `mcp.json` or logs. Redirects are rejected, so configure the final URL. For stdio servers, `env` sets literals and `envFrom` names variables read at startup. Children get a small platform allowlist plus what you configure.

Then connect an agent. `aifuel mcp setup --agent HOST` writes the managed entry into the host's config (backup and `--dry-run` supported, `--remove` detaches). Host IDs are `codex`, `claude`, `copilot`, `antigravity`, `devin`. Restart the host after changing its registration. A repeatable `--tool NAME` on `mcp gateway` restricts which tools a host sees.

## Quota webhooks

Each collection (dashboard refresh, `--json`, `--text`, MCP `get_status`) can POST events to configured endpoints. This suits Slack, Discord, or any HTTPS receiver. Configure `webhooks.json` in the same `aifuel` user config directory as `mcp.json`.

```json
{
  "webhooks": [
    { "url": "https://hooks.slack.com/services/...", "events": ["threshold_crossed", "quota_reset"], "threshold_percent": 90 }
  ],
  "defaults": { "events": ["threshold_crossed", "quota_reset"], "threshold_percent": 90 }
}
```

`threshold_crossed` fires when a quota window's consumed share reaches `threshold_percent` (default 90). `quota_reset` fires when a window that was over threshold comes back under it, because the window reset or quota was replenished. `events` and `threshold_percent` fall back to `defaults`, then to the built-ins. A payload looks like this.

```json
{ "event": "threshold_crossed", "provider": "claude", "provider_name": "Claude Code", "window": "Current session", "window_period": "5h", "authoritative": true, "percent_used": 95.0, "percent_remaining": 5.0, "threshold_percent": 90, "reset_at": 1893456000.0, "checked_at": 1790879303.8 }
```

`reset_at` and `checked_at` are Unix seconds. Endpoints must use HTTPS, or HTTP only on loopback, the same trust rule as the MCP gateway. Each crossing notifies once per window and threshold. The state lives in `webhook-state.json` so restarts don't re-announce. Delivery is at-most-once with short timeouts. Failures are logged to stderr without affecting collection.

## Server mode and the dashboard bind

`--host` and `--port` change the dashboard bind. A non-loopback `--host` also exposes the Connect form's key submission to clients that can reach the port, and switches to remote mode. The listener fronts an OpenAI and Anthropic compatible endpoint (`/v1/chat/completions`, `/v1/responses`, `/v1/messages`, `/v1/embeddings`, `/v1/models`) with per-key model allowlists. Remote mode requires an admin password, puts the dashboard and `/api/*` behind a sign-in, and makes `/v1` refuse to answer until at least one gateway key exists. See [deploy-vps.md](deploy-vps.md) for TLS and Docker.

## How it works

- Credentials are read locally only, from the same files your CLIs already use. Tokens are never printed and are sent only to their own provider's usage endpoint.
- Discovery is filesystem-only. It never calls an API, refreshes a token, or writes credentials. One provider's failure doesn't block the rest, and JSON reports it in `discovery_errors`.
- Results cache in-process for 300s unless a refresh is requested. The dashboard's 5-minute auto-refresh is opt-in and countdowns tick every second.
- Providers rank by their authoritative weekly or monthly window, else soonest reset. Depleted providers sort last.
- Antigravity's terms forbid third-party use of its OAuth tokens, so its quota is not collected. Runs (`agy`) and MCP setup still work.

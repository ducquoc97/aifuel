# ⛽ aifuel

**The fuel gauge for your AI coding subscriptions, and one interface for spending them.**

`aifuel` reads each provider's own usage endpoint and shows what is left on Claude Code, Codex, Copilot, Devin and more. It ranks them by soonest reset with a live countdown. It also runs prompts through any installed provider CLI and exposes quota, runs and a gateway to your agents over MCP. One native binary for Windows, Linux and macOS, in the browser, the terminal or an MCP host.

![aifuel usage dashboard](docs/screenshots/usage.png)

| Accounts | Credentials | Gateway keys |
|---|---|---|
| [![Accounts](docs/screenshots/accounts.png)](docs/screenshots/accounts.png) | [![Credentials](docs/screenshots/credentials.png)](docs/screenshots/credentials.png) | [![Gateway keys](docs/screenshots/gateway.png)](docs/screenshots/gateway.png) |

Screenshots use invented demo data. Regenerate them with `pnpm -C ui install && pnpm -C ui screenshots`.

## Install

```bash
./scripts/install.sh                 # Linux / macOS, installs `aifuel` into ~/.local/bin
./scripts/install.sh --uninstall
.\scripts\install.ps1                # Windows PowerShell, installs aifuel.exe into ~\.local\bin
.\scripts\install.ps1 -Uninstall
```

Set `BIN_DIR=/usr/local/bin` (or `-BinDir` on Windows) to change the target. The installers need Rust and Cargo. The installed command has no runtime requirement. You can also run `cargo build --release -p aifuel`.

Builds in several git worktrees can share compiled crates through `sccache`: `cargo install sccache --locked`, then `. scripts/cargo-env.sh` in your shell (the installer does this itself). The UI bundle is cached in `~/.cache/aifuel-build` by the build script, so a new worktree does not run pnpm again.

Maintainers: `scripts/release.sh prepare X.Y.Z` bumps the version and opens the PR; after it merges, `scripts/release.sh tag X.Y.Z --push` tags `origin/main` and starts the Release workflow. Without `--push` it only creates the tag locally.

To install the published release without cloning, run `cargo install aifuel --locked`. It needs Rust 1.88 or newer.

## Commands

| Command | What you get |
|---|---|
| `aifuel` | Web dashboard at `http://127.0.0.1:8787`. `--no-browser`, `--host` and `--port` change how it starts |
| `aifuel --text` | Colored terminal summary, good over SSH |
| `aifuel --json` | Stable normalized JSON for scripts and status bars (tmux, polybar, starship) |
| `aifuel run --provider ID\|auto --prompt "..."` | Run a prompt through a provider CLI. `auto` picks the one with the most quota left |
| `aifuel account list\|current\|add\|import\|switch\|rename\|remove\|run\|auto` | Several Claude Code, Codex and GitHub Copilot logins, each with its own quota (`aifuel account list` marks the active one per provider; `current` shows it offline; bare `aifuel account` prints help); PROVIDER is optional when the ID is unique (`aifuel account switch mxm`), `rename` changes an auto-assigned ID; a default login that isn't saved yet is saved automatically (set `AIFUEL_ACCOUNT_AUTOSAVE=0` to disable). A removed account is not automatically saved again; `add` saves it explicitly, and `switch` saves the current login before replacing it. |
| `aifuel auth list\|set-key\|set-session\|remove` | Stored API keys and browser-session credentials. `set-admin` sets the dashboard password |
| `aifuel mcp [execution\|gateway\|setup\|servers]` | MCP servers for status, agent runs and an external-server gateway |
| `aifuel profile ...` / `aifuel model ...` | Saved run defaults and the cached model catalog |
| `aifuel approve --run ID --input ID --decision accept\|decline\|cancel` | Answer a pending permission request |

Options, exit codes, auto routing, MCP config and webhooks are in [docs/usage.md](docs/usage.md).

A Claude switch is never blocked; if Claude Code is running, AI Fuel warns afterwards that it may overwrite the new login, so quit it first when you can. Automatic Claude account switching is disabled; Codex and Copilot automatic switching remains available.

## What it tracks

| Provider | Source | Reads credentials from |
|---|---|---|
| Claude Code | live | `~/.claude/.credentials.json` |
| Codex CLI | live | `~/.codex/auth.json` |
| GitHub Copilot | live | `~/.copilot/config.json` |
| Devin CLI | live | `credentials.toml` key |
| Antigravity CLI | not collected | Its terms forbid third-party use of its OAuth tokens. Runs (`agy`) and MCP setup still work |

Live means pulled from the provider's own API. A provider that cannot return live usage shows as an error, never a guess. API-key integrations for OpenRouter, Z.AI, DeepSeek and SiliconFlow also report live when their key is set.

## Run it on a server

The same listener serves an OpenAI and Anthropic compatible endpoint (`/v1/...`) with per-key model allowlists. A non-loopback `--host` turns on remote mode. It needs an admin password (`aifuel auth set-admin`), puts the dashboard behind a sign-in, and refuses `/v1` until a gateway key exists. Use Caddy or nginx for TLS, or the Docker image. See [docs/deploy-vps.md](docs/deploy-vps.md).

## How it works

- Credentials are read locally from the files your CLIs already use. Tokens are never printed and go only to their own provider's usage endpoint.
- Discovery is filesystem-only. It never calls an API, refreshes a token or writes credentials. One provider's failure does not block the rest.
- Results cache for 300 seconds. Auto-refresh is opt-in and countdowns tick every second.

## FAQ

**Does this send my tokens anywhere?** No. It calls only each provider's own usage endpoint. There is no server and no telemetry.

**Do I need API keys?** Not for monitoring. It reuses the logins your CLIs already have. Running through a `*:api-key` integration needs a key. A general GitHub CLI login does not count as a Copilot login.

**It only shows some providers.** It shows providers with local credentials. Log in to that provider's CLI, then refresh.

**Why not check each dashboard?** Five tabs do not tell you which limit you will hit first. `aifuel` does.

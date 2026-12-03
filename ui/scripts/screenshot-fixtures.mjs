// Invented data for the README screenshots. Nothing here comes from a real machine.

const H = 3600;
const D = 86400;

const win = (label, period, used, now, resetIn) => ({
  label,
  period,
  used_percent: used,
  remaining_percent: 100 - used,
  resets_at: Math.round(now + resetIn),
});

const claudeWindows = (now, a, b, c) => [
  win("Current session", "5h", a, now, 2.4 * H),
  win("Weekly", "weekly", b, now, 3.2 * D),
  win("Weekly Sonnet", "weekly", c, now, 3.2 * D),
];
const codexWindows = (now, a, b) => [
  win("5-hour limit", "5h", a, now, 3.1 * H),
  win("Weekly limit", "weekly", b, now, 5.5 * D),
];
const copilotWindows = (now, a, b) => [
  win("Premium requests", "monthly", a, now, 17 * D),
  win("Chat", "monthly", b, now, 17 * D),
];

export function accounts(now) {
  const acct = (provider, id, active, plan, windows) => ({
    provider,
    id,
    label: id,
    active,
    plan,
    ok: true,
    detail: null,
    windows,
  });
  return {
    accounts: [
      acct("claude", "demo-work", true, "max", claudeWindows(now, 38, 22, 9)),
      acct("claude", "demo-personal", false, "pro", claudeWindows(now, 71, 54, 40)),
      acct("codex", "demo-work", true, "business", codexWindows(now, 52, 31)),
      acct("codex", "demo-personal", false, "plus", codexWindows(now, 93, 77)),
      acct("copilot", "demo-work", true, "business", copilotWindows(now, 46, 12)),
      acct("copilot", "demo-oss", false, "pro", copilotWindows(now, 84, 35)),
    ],
  };
}

export function usageStream(now) {
  const provider = (key, name, plan, windows, resetIn) => ({
    provider: { key, name, plan, source: "live", windows, reset_at: Math.round(now + resetIn) },
  });
  return [
    { providers_expected: ["claude", "codex", "copilot", "devin"], discovery_errors: [] },
    provider("claude", "Claude Code", "max", claudeWindows(now, 38, 22, 9), 2.4 * H),
    provider("codex", "Codex CLI", "business", codexWindows(now, 52, 31), 3.1 * H),
    provider("copilot", "GitHub Copilot", "business", copilotWindows(now, 46, 12), 17 * D),
    provider("devin", "Devin CLI", "team", [win("Agent compute units", "monthly", 61, now, 9 * D)], 9 * D),
    { done: true, generated_at: now },
  ];
}

export const authEntries = {
  integrations: [
    { id: "openrouter:api-key", name: "OpenRouter", kind: "api_key", stored: true, accepts_key: true, credential: "openrouter:demo-1", source: "stored credential openrouter:demo-1" },
    { id: "zai:api-key", name: "Z.AI", kind: "api_key", stored: true, accepts_key: true, credential: "zai:demo-1", source: "stored credential zai:demo-1" },
    { id: "groq:api-key", name: "Groq", kind: "api_key", stored: false, env_set: true, env_var: "GROQ_API_KEY", accepts_key: true },
    { id: "deepseek:api-key", name: "DeepSeek", kind: "api_key", stored: false, env_set: true, env_var: "DEEPSEEK_API_KEY", accepts_key: true },
    { id: "mistral:api-key", name: "Mistral", kind: "api_key", stored: false, env_set: false, env_var: "MISTRAL_API_KEY", accepts_key: true },
    { id: "together:api-key", name: "Together AI", kind: "api_key", stored: false, env_set: false, env_var: "TOGETHER_API_KEY", accepts_key: true },
    { id: "claude-web:web", name: "Claude (web session)", kind: "session", stored: true, accepts_key: true, credential: "claude-web:demo-1", source: "stored credential claude-web:demo-1" },
  ],
};

export function gatewayKeys(now) {
  return {
    keys: [
      { id: "key_demo_0001", name: "demo-laptop", prefix: "aifuel-gw-demo…a1b2", models: [], created_at: now - 21 * D, last_used_at: now - 0.2 * H },
      { id: "key_demo_0002", name: "demo-ci-runner", prefix: "aifuel-gw-demo…c3d4", models: ["auto", "codex"], created_at: now - 12 * D, last_used_at: now - 5 * H },
      { id: "key_demo_0003", name: "demo-notebook", prefix: "aifuel-gw-demo…e5f6", models: ["groq:api-key/llama-3.3-70b"], created_at: now - 6 * D },
      { id: "key_demo_0004", name: "demo-old-phone", prefix: "aifuel-gw-demo…g7h8", models: [], revoked: true, created_at: now - 60 * D, last_used_at: now - 40 * D },
    ],
  };
}

export const gatewayModels = {
  data: [{ id: "auto" }, { id: "codex" }, { id: "claude" }, { id: "copilot" }, { id: "groq:api-key/llama-3.3-70b" }],
};

export const gatewayProviders = { providers: [] };
export const gatewayLogs = { entries: [] };
export const gatewayRoutes = {};

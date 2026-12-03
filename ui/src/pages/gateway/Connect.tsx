import { Fragment, useCallback, useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { apiGet } from "@/lib/api";
import { Card } from "@/components/ui/card";
import { CopyButton, Msg, usePageHeader } from "./shared";
import { cn } from "@/lib/utils";

// Connect: endpoints and one client snippet at a time. Snippets are
// built against the real origin so the pasted config works verbatim.

const ORIGIN = window.location.origin;

const MODEL_NAMES: [string, string][] = [
  ["route or alias", "Resolved first, from Routes"],
  ["auto", "Planner picks the provider"],
  ["decide", "Like auto; a model picks the lead"],
  ["integration/model@effort", "Pin one integration"],
  ["model id", "Best provider that has it"],
];

const CLIENT_CARDS: { name: string; snippet: (o: string) => string }[] = [
  {
    name: "Cline / Roo Code",
    snippet: (o) =>
`API Provider:   OpenAI Compatible
Base URL:       ${o}/v1
API Key:        aifuel-gw-<your key>
Model:          auto`,
  },
  {
    name: "Codex CLI",
    snippet: (o) =>
`export OPENAI_BASE_URL=${o}/v1
export OPENAI_API_KEY=aifuel-gw-<your key>

# or in ~/.codex/config.toml:
# model_provider = "aifuel"
# model = "auto"
# [model_providers.aifuel]
# name     = "aifuel"
# base_url = "${o}/v1"
# wire_api = "chat"
# env_key  = "OPENAI_API_KEY"`,
  },
  {
    name: "aider",
    snippet: (o) =>
`aider --openai-api-base ${o}/v1 \\
      --openai-api-key aifuel-gw-<your key> \\
      --model openai/auto`,
  },
  {
    name: "LibreChat",
    snippet: (o) =>
`endpoints:
  custom:
    - name: "aifuel"
      baseURL: "${o}/v1"
      apiKey: "aifuel-gw-<your key>"
      models:
        default: ["auto"]
        fetch: true
      titleConvo: true
      modelDisplayLabel: "aifuel"`,
  },
  {
    name: "OpenAI SDK",
    snippet: (o) =>
`from openai import OpenAI

client = OpenAI(
    base_url="${o}/v1",
    api_key="aifuel-gw-<your key>",
)
resp = client.chat.completions.create(
    model="auto",
    messages=[{"role": "user", "content": "Say hello"}],
)`,
  },
  {
    name: "curl",
    snippet: (o) =>
`curl ${o}/v1/chat/completions \\
  -H "Content-Type: application/json" \\
  -H "Authorization: Bearer aifuel-gw-<your key>" \\
  -d '{
    "model": "auto",
    "messages": [{"role": "user", "content": "Say hello"}]
  }'`,
  },
];

export default function Connect() {
  const [hasKeys, setHasKeys] = useState<boolean | null>(null);
  const [error, setError] = useState("");
  const [client, setClient] = useState(0);

  const load = useCallback(async () => {
    try {
      const data = await apiGet<{ keys?: unknown[] }>("/api/gateway/keys");
      setHasKeys((data.keys || []).length > 0);
      setError("");
    } catch (e) {
      setError(`Could not check keys: ${(e as Error).message}`);
    }
  }, []);

  usePageHeader(load);
  useEffect(() => {
    load();
  }, [load]);

  const spec = CLIENT_CARDS[client];
  const endpoints = [
    { label: "OpenAI base URL", url: `${ORIGIN}/v1` },
    { label: "Anthropic messages", url: `${ORIGIN}/v1/messages` },
  ];

  return (
    <section aria-label="Connect">
      {hasKeys === false && (
        <div role="status" className="mb-3.5 flex flex-wrap items-center justify-between gap-3 rounded-[11px] border-[0.5px] border-warn/40 bg-warn-tint px-[18px] py-3">
          <div className="text-[13px] font-semibold text-warn">No keys yet - /v1 is open to any local client.</div>
          <Link
            to="/keys?tab=gateway"
            className="inline-flex items-center rounded-full bg-canvas px-3.5 py-[7px] text-[12.5px] font-semibold text-ink hover:bg-ink/[0.06]"
          >
            Create a key
          </Link>
        </div>
      )}

      {/* Hidden until the key check settles so the open-auth banner cannot push content down. */}
      <div className={hasKeys === null && !error ? "invisible" : undefined}>
        <Card className="px-[18px] py-1">
          {endpoints.map((e, i) => (
            <div key={e.label} className={cn("flex flex-wrap items-center justify-between gap-3 py-3", i > 0 && "border-t-[0.5px] border-hairline")}>
              <div className="min-w-[240px] flex-1">
                <div className="text-[13px] font-semibold tracking-[-0.006em]">{e.label}</div>
                <code className="mt-1.5 block select-all break-all rounded-lg border-[0.5px] border-line bg-pearl px-3 py-2 font-mono text-[12.5px] text-ink">
                  {e.url}
                </code>
              </div>
              <CopyButton text={e.url} />
            </div>
          ))}
        </Card>

        <div role="tablist" aria-label="Client" className="mt-5 flex flex-wrap gap-1.5">
          {CLIENT_CARDS.map((c, i) => (
            <button
              key={c.name}
              role="tab"
              type="button"
              aria-selected={client === i}
              onClick={() => setClient(i)}
              className={cn(
                "rounded-full px-3.5 py-1.5 text-[12.5px] font-medium transition-colors",
                client === i ? "bg-accent text-on-accent font-semibold" : "bg-ink/[0.04] text-ink-80 hover:bg-ink/[0.08]",
              )}
            >
              {c.name}
            </button>
          ))}
        </div>
        <Card className="mt-2.5 min-w-0 px-[18px] py-3.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-sm font-semibold tracking-[-0.008em]">{spec.name}</span>
            <CopyButton text={spec.snippet(ORIGIN)} />
          </div>
          <pre className="mt-2.5 overflow-x-auto whitespace-pre rounded-lg border-[0.5px] border-line bg-pearl px-3 py-2.5 font-mono text-[11.5px] leading-[1.5] text-ink">
            <code>{spec.snippet(ORIGIN)}</code>
          </pre>
        </Card>

        <details className="group mt-5 rounded-[11px] border-[0.5px] border-line bg-canvas px-[18px] py-3 shadow-[var(--shadow-card)]">
          <summary className="cursor-pointer text-[13px] font-semibold tracking-[-0.006em] marker:text-ink-48">Model names</summary>
          <dl className="m-0 mt-2.5 grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5 text-[12.5px] text-ink-80">
            {MODEL_NAMES.map(([name, meaning]) => (
              <Fragment key={name}>
                <dt><code className="rounded bg-ink/[0.04] px-1 text-xs">{name}</code></dt>
                <dd className="m-0 text-ink-48">{meaning}</dd>
              </Fragment>
            ))}
          </dl>
        </details>
      </div>
      <Msg>{error && <span className="text-err">{error}</span>}</Msg>
    </section>
  );
}

import { useCallback, useEffect, useMemo, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { toast } from "sonner";
import { apiGet, apiPost } from "@/lib/api";
import { cn } from "@/lib/utils";
import { usePageHeader } from "./shared";
import { ProviderRow, statusOf, type ProviderEntry } from "./ProviderRow";

// Providers: every integration the gateway can use, with its credentials.
// One flat row per integration, grouped by kind. Merges /api/gateway/providers
// (readiness), /api/auth (credentials) and /api/gateway/models (counts).

interface ProviderInfo {
  integration: string;
  provider: string;
  kind: string;
  ready?: boolean | null;
  embeddings?: boolean;
}
interface AuthInfo {
  id: string;
  name: string;
  kind: "api_key" | "session";
  stored: boolean;
  env_set?: boolean;
  env_var?: string;
  accepts_key?: boolean;
  credential?: string;
}

const KIND_ORDER = ["cli", "oauth", "api-key", "local", "web", "other"];
const KIND_LABEL: Record<string, string> = {
  cli: "CLI integrations",
  oauth: "OAuth integrations",
  "api-key": "API-key endpoints",
  local: "Local servers",
  web: "Web sessions",
  other: "Other",
};

const FILTERS = [
  { id: "ready", label: "Ready" },
  { id: "off", label: "Not set up" },
  { id: "unknown", label: "Unknown" },
  { id: "all", label: "All" },
] as const;
type Filter = (typeof FILTERS)[number]["id"];

const kindOfId = (id: string) => {
  const suffix = id.split(":")[1];
  return suffix && KIND_LABEL[suffix] ? suffix : "other";
};

async function postJson(path: string, body: unknown) {
  const r = await fetch(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
  const data = await r.json().catch(() => ({}));
  return { r, data: data as Record<string, unknown> };
}

export default function Providers() {
  const [params, setParams] = useSearchParams();
  const wanted = params.get("status");
  const filter: Filter = FILTERS.some((f) => f.id === wanted) ? (wanted as Filter) : "ready";
  const [rows, setRows] = useState<ProviderEntry[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState("");

  const load = useCallback(async () => {
    try {
      const [prov, auth, models] = await Promise.all([
        apiGet<{ providers?: ProviderInfo[] }>("/api/gateway/providers"),
        apiGet<{ integrations?: AuthInfo[] }>("/api/auth").catch(() => ({ integrations: [] as AuthInfo[] })),
        apiGet<{ data?: { id: string }[] }>("/api/gateway/models").catch(() => ({ data: [] as { id: string }[] })),
      ]);
      const counts = new Map<string, number>();
      for (const m of models.data ?? []) {
        const i = m.id.indexOf("/");
        if (i > 0) counts.set(m.id.slice(0, i), (counts.get(m.id.slice(0, i)) ?? 0) + 1);
      }
      const creds = new Map((auth.integrations ?? []).map((a) => [a.id, a]));
      const out: ProviderEntry[] = [];
      for (const p of prov.providers ?? []) {
        const c = creds.get(p.integration);
        out.push({
          id: p.integration,
          name: c?.name ?? p.integration,
          kind: KIND_LABEL[p.kind] ? p.kind : "other",
          provider: p.provider,
          ready: p.ready ?? null,
          embeddings: p.embeddings,
          acceptsKey: !!c?.accepts_key,
          stored: !!c?.stored,
          envVar: c && !c.accepts_key ? c.env_var : undefined,
          credential: c?.credential,
          models: counts.get(p.integration) ?? 0,
        });
        creds.delete(p.integration);
      }
      // Credential-only integrations (e.g. web sessions) the gateway does not list.
      for (const c of creds.values())
        out.push({
          id: c.id,
          name: c.name,
          kind: kindOfId(c.id),
          provider: c.id.split(":")[0],
          ready: c.stored || !!c.env_set,
          acceptsKey: !!c.accepts_key,
          stored: c.stored,
          envVar: c.accepts_key ? undefined : c.env_var,
          credential: c.credential,
          models: counts.get(c.id) ?? 0,
        });
      setRows(out);
      setError("");
    } catch (e) {
      setRows([]);
      setError(`Could not load providers: ${(e as Error).message}`);
    } finally {
      setLoaded(true);
    }
  }, []);

  usePageHeader(load);
  useEffect(() => {
    load();
  }, [load]);

  const counts = useMemo(() => {
    const c = { ready: 0, off: 0, unknown: 0, all: rows.length };
    for (const r of rows) c[statusOf(r)]++;
    return c;
  }, [rows]);

  const groups = useMemo(() => {
    const visible = rows.filter((r) => filter === "all" || statusOf(r) === filter);
    return KIND_ORDER.map((k) => [k, visible.filter((r) => r.kind === k)] as const).filter(([, v]) => v.length);
  }, [rows, filter]);

  const saveKey = async (p: ProviderEntry, key: string) => {
    setBusy(p.id);
    try {
      const { r, data } = await postJson("/api/auth/set-key", { integration: p.id, key });
      if (!r.ok || data.error) throw new Error(String(data.error || "HTTP " + r.status));
      toast.success(`Saved key for ${p.name}.`);
      await load();
      return true;
    } catch (e) {
      toast.error((e as Error).message);
      return false;
    } finally {
      setBusy("");
    }
  };

  const remove = async (p: ProviderEntry) => {
    if (!p.credential || !window.confirm(`Remove ${p.credential}?`)) return;
    setBusy(p.id);
    try {
      const { r, data } = await postJson("/api/auth/remove", { credential: p.credential });
      if (!r.ok || data.error) throw new Error(String(data.error || "HTTP " + r.status));
      toast.success("Removed.");
      await load();
    } catch (e) {
      toast.error((e as Error).message);
    } finally {
      setBusy("");
    }
  };

  // Explicit only: refreshes one integration's model list (never automatic).
  const fetchModels = async (p: ProviderEntry) => {
    setBusy(p.id);
    try {
      const { r, data } = await postJson("/api/gateway/models/refresh", { integration: p.id });
      if (r.status === 404 || r.status === 405) {
        toast.error("Fetch models unavailable.");
        return;
      }
      const list = (Array.isArray(data) ? data : (data.results ?? data.integrations ?? [])) as { integration: string; count: number; error?: string }[];
      const res = list.find((x) => x.integration === p.id) ?? list[0];
      const err = res?.error ?? (r.ok ? "" : String(data.error || "HTTP " + r.status));
      if (err) toast.error(`${p.name}: ${err}`);
      else toast.success(`${p.name}: ${res?.count ?? "?"} models.`);
      await load();
    } catch (e) {
      toast.error((e as Error).message);
    } finally {
      setBusy("");
    }
  };

  return (
    <section aria-label="Providers">
      <div role="group" aria-label="Filter by status" className="flex flex-wrap gap-1.5">
        {FILTERS.map((f) => (
          <button
            key={f.id}
            type="button"
            aria-pressed={filter === f.id}
            onClick={() => setParams(f.id === "ready" ? {} : { status: f.id }, { replace: true })}
            className={cn(
              "inline-flex min-h-8 items-center gap-1.5 rounded-full px-3 text-[12.5px] font-medium transition-colors",
              filter === f.id ? "bg-ink/[0.08] font-semibold text-ink" : "text-ink-48 hover:bg-ink/[0.04] hover:text-ink",
            )}
          >
            {f.label}
            <span className="tabular-nums text-ink-48">{counts[f.id]}</span>
          </button>
        ))}
      </div>
      {loaded && !error && groups.length === 0 && (
        <div className="py-5 text-[13px] text-ink-48">
          {filter === "ready" ? "Nothing is ready yet. Check Not set up to add a key or sign in." : "No integrations in this view."}
        </div>
      )}
      {groups.map(([kind, items]) => (
        <section key={kind} aria-label={KIND_LABEL[kind]} className="mt-5">
          <h3 className="border-b border-line pb-2 text-[13px] font-medium text-ink-48">{KIND_LABEL[kind]}</h3>
          <div className="divide-y divide-hairline">
            {items.map((p) => (
              <ProviderRow
                key={p.id}
                p={p}
                busy={busy === p.id}
                onSaveKey={(k) => saveKey(p, k)}
                onRemove={() => remove(p)}
                onFetch={() => fetchModels(p)}
              />
            ))}
          </div>
        </section>
      ))}
      {error && (
        <div role="status" className="mt-3 text-[12.5px] text-err">
          {error}
        </div>
      )}
    </section>
  );
}

import { Monogram } from "@/components/Monogram";
import { useCallback, useEffect, useState, type FormEvent } from "react";
import { toast } from "sonner";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";

// Credentials page: one row per credential-bearing HTTP integration,
// mirroring `aifuel auth list` for source status and `aifuel auth
// set-key`/`set-session`/`remove` for mutations. Material travels only
// inside its POST body to this loopback server; it is never rendered
// back into the page.

interface AuthEntry {
  id: string;
  name: string;
  kind: "api_key" | "session";
  stored: boolean;
  env_set?: boolean;
  env_var?: string;
  accepts_key?: boolean;
  credential?: string;
  source?: string;
}

function labels(entry: AuthEntry) {
  return entry.kind === "session"
    ? { noun: "session", stored: "Stored", placeholder: "Session token", aria: `session credential for ${entry.name}`, button: "Save", saved: "Stored session credential" }
    : { noun: "key", stored: "Stored", placeholder: "API key", aria: `API key for ${entry.name}`, button: "Save", saved: "Stored API key" };
}

async function post(path: string, body: unknown) {
  const r = await fetch(path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  let data: { error?: string; warnings?: string[] } = {};
  try {
    data = await r.json();
  } catch {
    /* non-JSON or empty body */
  }
  if (!r.ok || data.error) throw new Error(data.error || "HTTP " + r.status);
  return data;
}

function CredentialRow({ entry, onChanged }: { entry: AuthEntry; onChanged: () => void }) {
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const l = labels(entry);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const noun = entry.kind === "session" ? "session credential" : "API key";
    setBusy(true);
    try {
      await post("/api/auth/set-key", { integration: entry.id, key: value });
      setValue("");
      toast.success(`Saved ${noun}.`);
      onChanged();
    } catch (e2) {
      toast.error(String((e2 as Error).message || e2));
    } finally {
      setBusy(false);
    }
  };

  const remove = async () => {
    if (!entry.credential) return;
    if (!window.confirm(`Remove ${entry.credential}?`)) return;
    try {
      const data = await post("/api/auth/remove", { credential: entry.credential });
      const warnings = (data.warnings || []).join("; ");
      toast.success(`Removed.${warnings ? " " + warnings : ""}`);
      onChanged();
    } catch (e) {
      toast.error(String((e as Error).message || e));
    }
  };

  return (
    <div data-search-id={`credential:${entry.id}`} className="flex flex-wrap items-center justify-between gap-4 rounded-[11px] border-[0.5px] border-line bg-canvas px-[18px] py-3.5 shadow-[var(--shadow-card)]">
      <div className="min-w-[240px] flex-1">
        <div className="flex items-center gap-2 text-sm font-semibold tracking-[-0.008em]">
          <Monogram name={entry.id} size="inline" />
          <span>{entry.name} <span className="text-xs font-normal text-ink-48">{entry.id}</span></span>
        </div>
        <div className="mt-2 flex flex-wrap gap-1.5">
          {entry.stored ? (
            <Badge variant="ok">{l.stored}</Badge>
          ) : entry.env_set && entry.env_var ? (
            <Badge variant="accent">env {entry.env_var}</Badge>
          ) : (
            <Badge>None</Badge>
          )}
        </div>
        {entry.source && (entry.stored || entry.env_set) && (
          <div className="mt-1.5 text-xs text-ink-48 tabular-nums">{entry.source}</div>
        )}
      </div>
      {entry.accepts_key ? (
        <form className="flex flex-none items-center gap-2" onSubmit={submit}>
          <Input
            type="password"
            autoComplete="off"
            spellCheck={false}
            placeholder={l.placeholder}
            aria-label={l.aria}
            className="w-[230px]"
            value={value}
            onChange={(e) => setValue(e.target.value)}
          />
          <Button type="submit" disabled={busy}>
            {l.button}
          </Button>
          {entry.stored && (
            <Button type="button" variant="danger" onClick={remove}>
              Remove
            </Button>
          )}
        </form>
      ) : (
        <div className="text-[12.5px] text-ink-ter">
          Set <code>{entry.env_var}</code> in your shell
        </div>
      )}
    </div>
  );
}

export default function Credentials() {
  const [entries, setEntries] = useState<AuthEntry[]>([]);
  const [error, setError] = useState("");

  const load = useCallback(async () => {
    try {
      const r = await fetch("/api/auth");
      const data: { integrations?: AuthEntry[]; error?: string } = await r
        .json()
        .catch(() => ({}));
      if (!r.ok || data.error) throw new Error(data.error || "HTTP " + r.status);
      setEntries(data.integrations || []);
      setError("");
    } catch (e) {
      setEntries([]);
      setError(`Could not load credentials: ${String((e as Error).message || e)}`);
    }
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  return (
    <section aria-label="Provider credentials">
      <div className="flex flex-col gap-2.5">
        {entries.length === 0 && !error && (
          <div className="text-[12.5px] text-ink-48">
            No integrations need credentials.
          </div>
        )}
        {entries.map((e) => (
          <CredentialRow key={e.id} entry={e} onChanged={load} />
        ))}
      </div>
      {error && (
        <div role="status" aria-live="polite" className="mt-3 text-[12.5px] text-err">
          {error}
        </div>
      )}
    </section>
  );
}

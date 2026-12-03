import { matchesModel, wholeWordHits } from "@/lib/modelSearch";
import { useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Monogram } from "@/components/Monogram";
import {
  refreshCatalog,
  summarizeRefresh,
  useModels,
  type CacheInfo,
  type ModelEntry,
} from "@/lib/models";
import { cn } from "@/lib/utils";

// One searchable picker for integration + model. Closed it shows the
// current `agent/model`; open it lists a "Latest" group on top, then every
// integration. Choosing an integration drills into its models; where an
// integration has no catalog (copilot, opencode, local, *:api-key ...) the
// typed text is accepted as the model id, so the picker is never a dead
// end. The footer refreshes the server-side model discovery.

const AUTO_AGENTS = new Set(["auto", "decide"]);
const MAX_ROWS = 60;

export interface PickPatch {
  agent: string;
  model: string;
  raw?: boolean;
  rawText?: string;
}

type Row =
  | { kind: "header"; label: string }
  | { kind: "integration"; agent: string; count: number }
  | { kind: "model"; agent: string; model: string; entry?: ModelEntry; showAgent: boolean }
  | { kind: "free"; patch: PickPatch; label: string };

// Latest flag first, then newest release, then the server's order.
function byFreshness(a: ModelEntry, b: ModelEntry): number {
  const latest = Number(!!b.latest) - Number(!!a.latest);
  if (latest) return latest;
  return (b.released || "").localeCompare(a.released || "");
}

export function modelsOf(entries: ModelEntry[], agent: string): ModelEntry[] {
  const prefix = agent + "/";
  return entries
    .filter((e) => e.id?.startsWith(prefix))
    .map((e, i) => ({ e, i }))
    .sort((x, y) => byFreshness(x.e, y.e) || x.i - y.i)
    .map((x) => x.e);
}

function ago(seconds: number): string {
  const age = Math.max(0, Date.now() / 1000 - seconds);
  if (age < 3600) return `${Math.max(1, Math.round(age / 60))}m ago`;
  if (age < 86400) return `${Math.round(age / 3600)}h ago`;
  return `${Math.round(age / 86400)}d ago`;
}

export function buildRows(
  entries: ModelEntry[],
  integrations: string[],
  scope: string | null,
  query: string,
): Row[] {
  const q = query.trim().toLowerCase();
  const rows: Row[] = [];
  if (scope) {
    const models = modelsOf(entries, scope)
      .filter((e) => matchesModel(query, e.id, e.label))
      .map((e, i) => ({ e, i, w: wholeWordHits(query, e.id, e.label) }))
      .sort((x, y) => y.w - x.w || x.i - y.i)
      .map((x) => x.e);
    if (!q) rows.push({ kind: "model", agent: scope, model: "", showAgent: false });
    for (const entry of models.slice(0, MAX_ROWS)) {
      rows.push({
        kind: "model",
        agent: scope,
        model: entry.id.slice(scope.length + 1),
        entry,
        showAgent: false,
      });
    }
    const typed = query.trim();
    if (typed && !models.some((e) => e.id === `${scope}/${typed}`)) {
      rows.push({
        kind: "free",
        patch: { agent: scope, model: typed },
        label: `Use ${scope}/${typed}`,
      });
    }
    return rows;
  }

  const count = (agent: string) => entries.filter((e) => e.id?.startsWith(agent + "/")).length;
  if (!q) {
    const latest = entries
      .filter((e) => e.latest && e.id.includes("/"))
      .slice(0, 8);
    if (latest.length) {
      rows.push({ kind: "header", label: "Latest" });
      for (const entry of latest) {
        const agent = entry.id.slice(0, entry.id.indexOf("/"));
        rows.push({ kind: "model", agent, model: entry.id.slice(agent.length + 1), entry, showAgent: true });
      }
    }
    rows.push({ kind: "header", label: "Integrations" });
    for (const agent of integrations) rows.push({ kind: "integration", agent, count: count(agent) });
    return rows;
  }

  const hits = entries
    .filter(
      (e) =>
        e.id?.includes("/") && matchesModel(query, e.id, e.label),
    )
    .map((e, i) => ({ e, i, p: Number(e.id.toLowerCase().startsWith(q)), w: wholeWordHits(query, e.id, e.label) }))
    .sort((x, y) => y.p - x.p || y.w - x.w || byFreshness(x.e, y.e) || x.i - y.i)
    .slice(0, MAX_ROWS);
  const agents = integrations.filter((a) => a.toLowerCase().includes(q));
  if (agents.length) {
    rows.push({ kind: "header", label: "Integrations" });
    for (const agent of agents) rows.push({ kind: "integration", agent, count: count(agent) });
  }
  if (hits.length) {
    rows.push({ kind: "header", label: "Models" });
    for (const { e } of hits) {
      const agent = e.id.slice(0, e.id.indexOf("/"));
      rows.push({ kind: "model", agent, model: e.id.slice(agent.length + 1), entry: e, showAgent: true });
    }
  }
  const typed = query.trim();
  const slash = typed.indexOf("/");
  const head = slash > 0 ? typed.slice(0, slash) : "";
  if (head && integrations.includes(head)) {
    rows.push({
      kind: "free",
      patch: { agent: head, model: typed.slice(slash + 1) },
      label: `Use ${typed}`,
    });
  } else {
    rows.push({
      kind: "free",
      patch: { agent: "", model: "", raw: true, rawText: typed },
      label: `Use "${typed}" as a custom selector`,
    });
  }
  return rows;
}

export function SelectorCombobox({
  agent,
  model,
  raw,
  integrations,
  stack,
  disabled,
  placeholder = "integration / model…",
  compact,
  onPick,
  onInteract,
}: {
  agent: string;
  model: string;
  raw: boolean;
  integrations: string[];
  stack?: boolean;
  disabled?: boolean;
  placeholder?: string;
  compact?: boolean;
  onPick: (patch: PickPatch) => void;
  onInteract?: () => void;
}) {
  const { entries, cache, refresh } = useModels();
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [scope, setScope] = useState<string | null>(null);
  const [highlight, setHighlight] = useState(0);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState("");
  const wrapRef = useRef<HTMLDivElement>(null);
  const popRef = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ top: number; left: number } | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  const rows = useMemo(() => buildRows(entries, integrations, scope, query), [entries, integrations, scope, query]);
  const selectable = useMemo(() => rows.filter((r) => r.kind !== "header"), [rows]);

  const close = () => {
    setOpen(false);
    setQuery("");
    setScope(null);
    setStatus("");
  };

  useEffect(() => {
    const onDoc = (e: MouseEvent) => {
      const t = e.target as Node;
      if (wrapRef.current?.contains(t) || popRef.current?.contains(t)) return;
      close();
    };
    document.addEventListener("mousedown", onDoc);
    return () => document.removeEventListener("mousedown", onDoc);
  }, []);

  useEffect(() => {
    setHighlight(0);
  }, [query, scope, open]);

  useEffect(() => {
    if (open) {
      refresh();
      inputRef.current?.focus();
    }
  }, [open, refresh]);

  const choose = (row: Row) => {
    if (row.kind === "header") return;
    if (row.kind === "integration") {
      if (AUTO_AGENTS.has(row.agent)) {
        onPick({ agent: row.agent, model: "" });
        close();
      } else {
        setScope(row.agent);
        setQuery("");
      }
      return;
    }
    onInteract?.();
    onPick(row.kind === "model" ? { agent: row.agent, model: row.model } : row.patch);
    close();
  };

  const refreshNow = async () => {
    setBusy(true);
    setStatus("");
    try {
      setStatus(summarizeRefresh(await refreshCatalog(scope || undefined)));
    } catch (e) {
      setStatus(`Refresh failed: ${(e as Error).message}`);
    } finally {
      setBusy(false);
    }
  };

  const info: CacheInfo | undefined = scope ? cache[scope] : undefined;
  const label = raw ? "custom selector" : agent ? (model ? `${agent}/${model}` : agent) : "";

  let selectableIndex = -1;
  return (
    <div ref={wrapRef} className={cn("relative min-w-0", stack ? "w-full" : compact ? "w-[200px] max-w-full" : "w-[300px] max-w-full")}>
      <button
        type="button"
        aria-label="Model selector"
        aria-haspopup="listbox"
        aria-expanded={open}
        disabled={disabled}
        onClick={() => {
          onInteract?.();
          const r = wrapRef.current?.getBoundingClientRect();
          if (r) {
            const left = Math.max(8, Math.min(r.left, window.innerWidth - 348));
            const top = r.bottom + 4 + 360 > window.innerHeight ? Math.max(8, r.top - 4 - 360) : r.bottom + 4;
            setPos({ top, left });
          }
          setOpen((o) => !o);
        }}
        className="flex h-8 w-full items-center gap-1.5 rounded-lg border-[0.5px] border-line bg-pearl px-2.5 text-left font-mono text-xs text-ink focus:border-accent focus:outline-none focus:ring-[3px] focus:ring-accent/15 disabled:opacity-55"
      >
        {agent && !raw && <Monogram name={agent} size="inline" />}
        <span className={cn("min-w-0 flex-1 truncate", !label && "text-ink-ter")}>
          {label || placeholder}
        </span>
        <span aria-hidden className="text-ink-ter">▾</span>
      </button>
      {open && pos && createPortal(
        <div
          ref={popRef}
          style={{ top: pos.top, left: pos.left }}
          className="fixed z-50 w-[340px] max-w-[90vw] rounded-lg border-[0.5px] border-line bg-canvas shadow-[var(--shadow-pop)]">
          <div className="flex items-center gap-1.5 border-b-[0.5px] border-line p-1.5">
            {scope && (
              <button
                type="button"
                className="shrink-0 rounded px-1.5 py-0.5 font-mono text-[11px] text-accent hover:bg-ink/[0.04]"
                title="Back to all integrations"
                onClick={() => {
                  setScope(null);
                  setQuery("");
                }}
              >
                ‹ {scope}
              </button>
            )}
            <input
              ref={inputRef}
              aria-label="Search models"
              autoComplete="off"
              className="min-w-0 flex-1 bg-transparent px-1 py-0.5 font-mono text-xs text-ink placeholder:text-ink-ter focus:outline-none"
              placeholder={scope ? "search or type a model id" : "search integrations and models"}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "ArrowDown") {
                  e.preventDefault();
                  setHighlight((h) => Math.min(h + 1, selectable.length - 1));
                } else if (e.key === "ArrowUp") {
                  e.preventDefault();
                  setHighlight((h) => Math.max(h - 1, 0));
                } else if (e.key === "Enter") {
                  e.preventDefault();
                  if (selectable[highlight]) choose(selectable[highlight]);
                } else if (e.key === "Escape") {
                  close();
                } else if (e.key === "Backspace" && !query && scope) {
                  setScope(null);
                }
              }}
            />
          </div>
          <div role="listbox" className="max-h-64 overflow-auto py-1">
            {rows.map((row, i) => {
              if (row.kind === "header") {
                return (
                  <div key={`h-${row.label}-${i}`} className="px-2.5 pb-0.5 pt-1.5 text-[10px] font-medium uppercase tracking-wide text-ink-48">
                    {row.label}
                  </div>
                );
              }
              selectableIndex += 1;
              const active = selectableIndex === highlight;
              const cls = cn(
                "flex w-full items-center gap-1.5 px-2.5 py-1 text-left font-mono text-[11.5px] text-ink-80",
                active ? "bg-accent-tint text-accent" : "hover:bg-ink/[0.04]",
              );
              const index = selectableIndex;
              return (
                <button
                  key={`${row.kind}-${i}`}
                  type="button"
                  role="option"
                  aria-selected={active}
                  className={cls}
                  onMouseDown={(e) => e.preventDefault()}
                  onMouseEnter={() => setHighlight(index)}
                  onClick={() => choose(row)}
                >
                  <RowBody row={row} />
                </button>
              );
            })}
            {scope && !modelsOf(entries, scope).length && !query && (
              <div className="px-2.5 py-1.5 text-[11px] leading-[1.4] text-ink-48">
                No model list for {scope} yet. Type any model id and press Enter, or refresh.
              </div>
            )}
          </div>
          <div className="flex items-center gap-2 border-t-[0.5px] border-line px-2 py-1.5">
            <button
              type="button"
              disabled={busy}
              onClick={refreshNow}
              className="rounded border-[0.5px] border-line px-2 py-0.5 text-[11px] text-ink-80 hover:bg-ink/[0.04] disabled:opacity-55"
            >
              {busy ? "Refreshing…" : scope ? `Refresh ${scope}` : "Refresh models"}
            </button>
            <button
              type="button"
              className="text-[11px] text-ink-48 hover:text-ink"
              onClick={() => {
                onPick({ agent: "", model: "", raw: true, rawText: "" });
                close();
              }}
            >
              custom selector…
            </button>
            {info && !status && (
              <span className="ml-auto truncate text-[10.5px] text-ink-48" title={info.source}>
                {info.count} cached {ago(info.fetched_at)}
                {info.stale ? " · stale" : ""}
              </span>
            )}
          </div>
          {status && (
            <div role="status" className="border-t-[0.5px] border-line px-2.5 py-1.5 text-[11px] leading-[1.4] text-ink-48">
              {status}
            </div>
          )}
        </div>,
        document.body,
      )}
    </div>
  );
}

function RowBody({ row }: { row: Row }) {
  if (row.kind === "integration") {
    return (
      <>
        <Monogram name={row.agent} size="inline" />
        <span className="truncate">{row.agent}</span>
        <span className="ml-auto shrink-0 font-sans text-[10.5px] text-ink-48">
          {AUTO_AGENTS.has(row.agent) ? "gateway picks" : row.count ? `${row.count} models` : "type a model"}
        </span>
      </>
    );
  }
  if (row.kind === "free") {
    return <span className="truncate font-sans">{row.label}</span>;
  }
  if (row.kind === "model") {
    const text = !row.model
      ? `${row.agent} (default model)`
      : row.showAgent
        ? `${row.agent}/${row.model}`
        : row.model;
    return (
      <>
        <span className="truncate">{text}</span>
        {row.entry?.label && row.entry.label !== row.model && (
          <span className="shrink-0 truncate font-sans text-[10.5px] text-ink-48">{row.entry.label}</span>
        )}
        {row.entry?.latest && (
          <span className="ml-auto shrink-0 rounded bg-accent-tint px-1 font-sans text-[9.5px] uppercase tracking-wide text-accent">
            latest
          </span>
        )}
        {row.entry && row.entry.verified === false && (
          <span
            className="shrink-0 rounded bg-warn-tint px-1 font-sans text-[9.5px] uppercase tracking-wide text-warn"
            title="Not in the provider's discovered catalog"
          >
            unverified
          </span>
        )}
      </>
    );
  }
  return null;
}

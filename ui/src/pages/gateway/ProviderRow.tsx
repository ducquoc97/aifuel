import { useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Monogram } from "@/components/Monogram";
import { RowMenu, type RowMenuItem } from "@/components/RowMenu";

export interface ProviderEntry {
  id: string;
  name: string;
  kind: string;
  provider: string;
  // true: credential or sign-in found locally; false: absent; null: could not check.
  ready: boolean | null;
  embeddings?: boolean;
  acceptsKey: boolean;
  stored: boolean;
  envVar?: string;
  credential?: string;
  models: number;
}

const SIGN_IN: Record<string, string> = {
  claude: "claude",
  codex: "codex login",
  copilot: "copilot login",
  devin: "devin auth login",
  cursor: "cursor-agent login",
  opencode: "opencode auth login",
  antigravity: "antigravity",
};

// Dot semantics: green = credential or sign-in found locally (configured, not
// proven working); gray = absent; amber = could not be checked.
const DOT: Record<string, [string, string]> = {
  ready: ["var(--ok)", "Ready: credential or sign-in found"],
  off: ["var(--ink-ter)", "Not set up"],
  unknown: ["var(--warn)", "Unknown: could not check"],
};

export const statusOf = (p: ProviderEntry) => (p.ready === true ? "ready" : p.ready === false ? "off" : "unknown");

export function ProviderRow({
  p,
  busy,
  onSaveKey,
  onRemove,
  onFetch,
}: {
  p: ProviderEntry;
  busy: boolean;
  onSaveKey: (key: string) => Promise<boolean>;
  onRemove: () => void;
  onFetch: () => void;
}) {
  const [adding, setAdding] = useState(false);
  const [value, setValue] = useState("");
  const status = statusOf(p);
  const [color, dotTitle] = DOT[status];

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!value.trim()) return;
    if (await onSaveKey(value)) {
      setValue("");
      setAdding(false);
    }
  };

  const items: RowMenuItem[] = [];
  if (p.acceptsKey && p.stored) items.push({ label: "Replace key", onSelect: () => setAdding(true), disabled: busy });
  if (p.stored) items.push({ label: "Remove key", onSelect: onRemove, disabled: busy });

  let action: React.ReactNode = null;
  if (status !== "ready") {
    if (p.acceptsKey && adding) {
      action = null;
    } else if (p.acceptsKey) {
      action = (
        <Button size="sm" onClick={() => setAdding(true)} aria-label={`Add key for ${p.name}`}>
          Add key
        </Button>
      );
    } else {
      const cmd = SIGN_IN[p.provider];
      action = (
        <span className="text-xs text-ink-48">
          {p.envVar ? (
            <>Set <code>{p.envVar}</code></>
          ) : p.kind === "local" ? (
            <>Start {p.provider}</>
          ) : (
            <>Sign in with <code>{cmd ?? `${p.provider} login`}</code></>
          )}
        </span>
      );
    }
  } else {
    action = (
      <Button variant="ghost" size="sm" disabled={busy} onClick={onFetch} aria-label={`Fetch models for ${p.name}`}>
        Fetch models
      </Button>
    );
  }

  return (
    <div data-search-id={`provider:${p.id}`} className="group py-2.5">
      <div className="flex min-h-9 items-center gap-3">
        <span aria-label={dotTitle} title={dotTitle} className="size-2 flex-none rounded-full" style={{ background: color }} />
        <Monogram name={p.provider} />
        <div className="min-w-0 flex-1">
          <span className="truncate text-[14px] font-medium tracking-[-0.011em]">{p.name}</span>
          <span className="ml-2 font-mono text-xs text-ink-48 max-sm:hidden">{p.id}</span>
        </div>
        <span className="flex-none text-xs tabular-nums text-ink-48" title="Models this integration exposes to routes">
          {p.models} {p.models === 1 ? "model" : "models"}
        </span>
        <div className="flex flex-none items-center gap-1">
          {action}
          {items.length > 0 ? <RowMenu label={`Actions for ${p.name}`} items={items} /> : <span className="size-8 max-sm:hidden" />}
        </div>
      </div>
      {adding && (
        <form className="mt-2 flex flex-wrap items-center gap-2 pl-5" onSubmit={submit}>
          <Input
            type="password"
            autoComplete="off"
            spellCheck={false}
            autoFocus
            placeholder="API key"
            aria-label={`API key for ${p.name}`}
            className="w-[260px] max-w-full"
            value={value}
            onChange={(e) => setValue(e.target.value)}
          />
          <Button type="submit" variant="primary" disabled={busy || !value.trim()}>
            Save
          </Button>
          <Button variant="ghost" onClick={() => { setAdding(false); setValue(""); }}>
            Cancel
          </Button>
        </form>
      )}
    </div>
  );
}

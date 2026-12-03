import { useCallback, useEffect, useState, type FormEvent } from "react";
import { toast } from "sonner";
import { apiGet, apiPost } from "@/lib/api";
import { fmtDate } from "@/lib/format";
import { useModels } from "@/lib/models";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { RowMenu } from "@/components/RowMenu";
import { TagInput } from "@/components/TagInput";
import { CopyButton, Msg, usePageHeader } from "./shared";
import { cn } from "@/lib/utils";

// API Keys: create, list, edit model allowlist, revoke.

interface GatewayKey {
  id: string;
  name: string;
  prefix: string;
  models?: string[];
  revoked?: boolean;
  created_at?: number;
  last_used_at?: number;
}

export default function Keys() {
  const [keys, setKeys] = useState<GatewayKey[]>([]);
  const [error, setError] = useState("");
  const [editing, setEditing] = useState<string | null>(null);
  const [editModels, setEditModels] = useState<string[]>([]);
  const [newName, setNewName] = useState("");
  const [newModels, setNewModels] = useState<string[]>([]);
  const [newKey, setNewKey] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const { ids: modelIds, refresh: refreshModels } = useModels();

  const load = useCallback(async () => {
    try {
      const data = await apiGet<{ keys?: GatewayKey[] }>("/api/gateway/keys");
      const list = data.keys || [];
      setKeys(list);
      setEditing((cur) => (cur && !list.some((k) => k.id === cur) ? null : cur));
      setError("");
    } catch (e) {
      setKeys([]);
      setError(`Could not load keys: ${(e as Error).message}`);
    }
  }, []);

  const refreshAll = useCallback(async () => {
    await Promise.allSettled([load(), refreshModels(true)]);
  }, [load, refreshModels]);
  usePageHeader(refreshAll);
  useEffect(() => {
    load();
    refreshModels();
  }, [load, refreshModels]);

  // POST /api/gateway/keys omits `models` when the allowlist is empty -
  // an empty list would store a permit-nothing allowlist instead.
  const create = async (e: FormEvent) => {
    e.preventDefault();
    const name = newName.trim();
    if (!name) {
      setError("Give the key a name first.");
      return;
    }
    setBusy(true);
    try {
      const body: { name: string; models?: string[] } = { name };
      if (newModels.length) body.models = newModels;
      const data = await apiPost<{ key?: string }>("/api/gateway/keys", body);
      setNewName("");
      setNewModels([]);
      setNewKey(data.key || "");
      load();
    } catch (e2) {
      setError((e2 as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const saveModels = async (id: string) => {
    try {
      const body: { id: string; models?: string[] } = { id };
      if (editModels.length) body.models = editModels;
      await apiPost("/api/gateway/keys/update", body);
      setEditing(null);
      toast.success("Updated model allowlist.");
      load();
    } catch (e) {
      toast.error(`Update failed: ${(e as Error).message}`);
    }
  };

  const revoke = async (k: GatewayKey) => {
    if (!window.confirm(`Revoke gateway key "${k.name || k.id}"? Apps using it stop working immediately.`))
      return;
    try {
      await apiPost("/api/gateway/keys/revoke", { id: k.id });
      toast.success(`Revoked ${k.name || k.id}.`);
      load();
    } catch (e) {
      toast.error(`Revoke failed: ${(e as Error).message}`);
    }
  };

  return (
    <section aria-label="API Keys">
      {newKey !== null && (
        <div role="status" className="mb-3.5 flex flex-wrap items-center justify-between gap-4 border-b border-line pb-3.5">
          <div className="min-w-0">
            <div className="text-[13px] font-semibold">Copy this key now. It is shown once.</div>
            <div className="mt-1 select-all break-all font-mono text-xs text-ink">{newKey}</div>
          </div>
          <div className="flex gap-2">
            <CopyButton text={newKey} className="text-ink" />
            <Button type="button" variant="ghost" onClick={() => setNewKey(null)}>Done</Button>
          </div>
        </div>
      )}

      <form className="flex flex-col gap-2" onSubmit={create}>
        <div className="flex flex-wrap items-center gap-2">
          <Input
            name="name"
            maxLength={80}
            required
            placeholder="Key name"
            aria-label="Key name"
            className="w-[220px]"
            value={newName}
            onChange={(e) => setNewName(e.target.value)}
          />
          <Button type="submit" disabled={busy}>Create key</Button>
        </div>
        <TagInput
          values={newModels}
          onChange={setNewModels}
          listId="gw-model-list"
          suggestions={modelIds}
          placeholder="Allowed models (empty = all)"
          aria-label="Model allowlist, optional"
        />
      </form>

      <div className="mt-4 divide-y divide-hairline border-t border-line">
        {keys.length === 0 && <div className="py-5 text-[13px] text-ink-48">No keys yet.</div>}
        {keys.map((k) => (
          <div key={k.id} data-search-id={`key:${k.id}`} className={cn("py-2.5", k.revoked && "opacity-60")}>
            <div className="flex min-h-9 items-center gap-3">
              <div className="min-w-0 flex-1">
                <span className="text-[14px] font-medium tracking-[-0.011em]">{k.name}</span>
                <span className="ml-2 font-mono text-xs text-ink-48" title={k.id}>{k.prefix}</span>
              </div>
              <span className="flex-none text-xs text-ink-48 max-sm:hidden">
                {k.revoked ? "revoked" : k.last_used_at ? `used ${fmtDate(k.last_used_at)}` : "never used"}
              </span>
              {k.revoked ? (
                <span className="size-8 flex-none" />
              ) : (
                <RowMenu
                  label={`Actions for ${k.name}`}
                  items={[
                    { label: "Edit models", onSelect: () => { setEditing(k.id); setEditModels(k.models || []); } },
                    { label: "Revoke", onSelect: () => revoke(k) },
                  ]}
                />
              )}
            </div>
            {editing === k.id ? (
              <div className="mt-1.5 flex flex-col items-start gap-2">
                <TagInput
                  values={editModels}
                  onChange={setEditModels}
                  listId="gw-model-list"
                  suggestions={modelIds}
                  placeholder="Allowed models (empty = all)"
                  autoFocus
                />
                <div className="flex gap-2">
                  <Button size="sm" variant="primary" onClick={() => saveModels(k.id)}>Save</Button>
                  <Button size="sm" variant="ghost" onClick={() => setEditing(null)}>Cancel</Button>
                </div>
              </div>
            ) : (
              <div className="text-xs text-ink-48">
                {k.models && k.models.length ? k.models.join(", ") : "all models"} · created {fmtDate(k.created_at)}
              </div>
            )}
          </div>
        ))}
      </div>
      <Msg>{error && <span className="text-err">{error}</span>}</Msg>
    </section>
  );
}

import { useCallback, useEffect, useState, type FormEvent } from "react";
import { toast } from "sonner";
import { apiGet, apiPost } from "@/lib/api";
import { fmtDate } from "@/lib/format";
import { useModels } from "@/lib/models";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { RowMenu } from "@/components/RowMenu";
import { ModelAllowlist } from "@/components/ModelAllowlist";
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
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState("");
  const [editing, setEditing] = useState<string | null>(null);
  const [editModels, setEditModels] = useState<string[] | null>(null);
  const [newName, setNewName] = useState("");
  const [newModels, setNewModels] = useState<string[] | null>(null);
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
      setError(`Could not load keys: ${(e as Error).message}`);
    } finally {
      setLoaded(true);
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

  // The API omits `models` for "all models" - an empty list would store a
  // permit-nothing allowlist instead, so "Only selected" needs >= 1 entry.
  const name = newName.trim();
  const canCreate = !!name && (newModels === null || newModels.length > 0);

  const create = async (e: FormEvent) => {
    e.preventDefault();
    if (!canCreate) return;
    setBusy(true);
    try {
      const body: { name: string; models?: string[] } = { name };
      if (newModels) body.models = newModels;
      const data = await apiPost<{ key?: string }>("/api/gateway/keys", body);
      setNewName("");
      setNewModels(null);
      setNewKey(data.key || "");
      load();
    } catch (e2) {
      setError((e2 as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const saveModels = async (id: string) => {
    if (editModels?.length === 0) {
      toast.error("Add at least one model, or choose All models.");
      return;
    }
    try {
      const body: { id: string; models?: string[] } = { id };
      if (editModels) body.models = editModels;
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
      <section aria-label="New key">
        <h3 className="border-b border-line pb-2 text-[13px] font-medium text-ink-48">New key</h3>
        <form className="flex flex-col gap-3 py-3" onSubmit={create}>
          <div className="grid grid-cols-[96px_1fr] items-center gap-x-3 max-sm:grid-cols-1 max-sm:gap-y-1.5">
            <label htmlFor="gw-key-name" className="text-[12.5px] text-ink-48">Name</label>
            <Input
              id="gw-key-name"
              name="name"
              maxLength={80}
              placeholder="e.g. cursor-laptop"
              className="h-8 w-full max-w-[320px]"
              value={newName}
              onChange={(e) => setNewName(e.target.value)}
            />
          </div>
          <div className="grid grid-cols-[96px_1fr] items-start gap-x-3 max-sm:grid-cols-1 max-sm:gap-y-1.5">
            <span className="flex h-8 items-center text-[12.5px] text-ink-48">Access</span>
            <ModelAllowlist value={newModels} onChange={setNewModels} name="new key" />
          </div>
          <div className="grid grid-cols-[96px_1fr] items-center gap-x-3 max-sm:grid-cols-1">
            <span className="max-sm:hidden" />
            <div className="flex items-center gap-3">
              <Button type="submit" variant="primary" disabled={busy || !canCreate}>Create key</Button>
              <span className="text-xs text-ink-48">
                {newModels !== null && newModels.length === 0
                  ? "Pick at least one model, or choose All models."
                  : "The key is shown once after creating."}
              </span>
            </div>
          </div>
        </form>
      </section>

      {newKey !== null && (
        <div role="status" className="mt-2 flex flex-wrap items-center justify-between gap-3 rounded-lg bg-fill-3 px-3.5 py-3">
          <div className="min-w-0">
            <div className="text-[13px] font-semibold">Copy this key now. It is shown once.</div>
            <div className="mt-1 select-all break-all font-mono text-xs text-ink">{newKey}</div>
          </div>
          <div className="flex gap-2">
            <CopyButton text={newKey} />
            <Button type="button" variant="ghost" onClick={() => setNewKey(null)}>Done</Button>
          </div>
        </div>
      )}

      <section aria-label="Existing keys" className="mt-5">
        <h3 className="border-b border-line pb-2 text-[13px] font-medium text-ink-48">Keys</h3>
        <div className="divide-y divide-hairline">
          {!loaded && [0, 1].map((i) => (
            <div key={i} aria-hidden className="py-2.5">
              <div className="min-h-9" />
              <div className="h-4" />
            </div>
          ))}
          {loaded && keys.length === 0 && !error && <div className="py-5 text-[13px] text-ink-48">No keys yet.</div>}
          {keys.map((k) => (
            <div key={k.id} data-search-id={`key:${k.id}`} className={cn("py-2.5", k.revoked && "opacity-60")}>
              <div className="flex min-h-9 items-center gap-3">
                <div className="min-w-0 flex-1">
                  <span className="text-[14px] font-medium tracking-[-0.011em]">{k.name}</span>
                  <span className="ml-2 font-mono text-xs text-ink-48" title={k.id}>{k.prefix}</span>
                </div>
                <span className="w-[132px] flex-none text-right text-xs text-ink-48 max-sm:hidden">
                  {k.revoked ? "revoked" : k.last_used_at ? `used ${fmtDate(k.last_used_at)}` : "never used"}
                </span>
                {k.revoked ? (
                  <span className="size-8 flex-none" />
                ) : (
                  <RowMenu
                    label={`Actions for ${k.name}`}
                    items={[
                      { label: "Edit models", onSelect: () => { setEditing(k.id); setEditModels(k.models?.length ? k.models : null); } },
                      { label: "Revoke", onSelect: () => revoke(k) },
                    ]}
                  />
                )}
              </div>
              {editing === k.id ? (
                <div className="mt-1.5 flex flex-col items-start gap-2">
                  <ModelAllowlist value={editModels} onChange={setEditModels} name={k.name} />
                  <div className="flex gap-2">
                    <Button variant="primary" onClick={() => saveModels(k.id)}>Save</Button>
                    <Button variant="ghost" onClick={() => setEditing(null)}>Cancel</Button>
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
      </section>
      <Msg>{error && <span className="text-err">{error}</span>}</Msg>
    </section>
  );
}

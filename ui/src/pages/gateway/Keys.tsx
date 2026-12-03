import { useCallback, useEffect, useState, type FormEvent } from "react";
import { toast } from "sonner";
import { apiGet, apiPost } from "@/lib/api";
import { fmtDate } from "@/lib/format";
import { useModels } from "@/lib/models";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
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
        <div role="status" className="mb-3.5 flex flex-wrap items-center justify-between gap-4 rounded-[11px] border-[0.5px] border-line bg-canvas px-[18px] py-3.5 shadow-[var(--shadow-card)]">
          <div className="min-w-0">
            <div className="text-[13px] font-semibold">Copy this key now. It is shown once.</div>
            <div className="mt-1 select-all break-all font-mono text-xs text-ink">{newKey}</div>
          </div>
          <div className="flex gap-2">
            <CopyButton text={newKey} />
            <Button type="button" onClick={() => setNewKey(null)}>Done</Button>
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

      {keys.length === 0 ? (
        <Card className="mt-3.5 px-[18px] py-5 text-center text-ink-ter">No keys yet.</Card>
      ) : (
      <Card className="mt-3.5 overflow-x-auto px-[18px] pb-2.5 pt-1.5">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Name</TableHead>
              <TableHead>Prefix</TableHead>
              <TableHead>Models</TableHead>
              <TableHead>Created</TableHead>
              <TableHead>Last used</TableHead>
              <TableHead>State</TableHead>
              <TableHead aria-label="Actions" />
            </TableRow>
          </TableHeader>
          <TableBody>
            {keys.map((k) => (
              <TableRow key={k.id} data-search-id={`key:${k.id}`} className={cn(k.revoked && "[&_td:not(:nth-last-child(-n+2))]:opacity-50")}>
                <TableCell className="font-medium text-ink">{k.name}</TableCell>
                <TableCell className="font-mono text-xs" title={k.id}>{k.prefix}</TableCell>
                <TableCell>
                  {editing === k.id ? (
                    <TagInput
                      values={editModels}
                      onChange={setEditModels}
                      listId="gw-model-list"
                      suggestions={modelIds}
                      placeholder="Allowed models"
                      autoFocus
                    />
                  ) : k.models && k.models.length ? (
                    k.models.map((m) => (
                      <span key={m} className="mb-0.5 mr-1 mt-0.5 inline-block break-all rounded-md bg-ink/[0.04] px-[7px] py-0.5 font-mono text-[11px] text-ink-48">
                        {m}
                      </span>
                    ))
                  ) : (
                    <span className="text-ink-48">all models</span>
                  )}
                </TableCell>
                <TableCell>{fmtDate(k.created_at)}</TableCell>
                <TableCell>
                  {k.last_used_at ? fmtDate(k.last_used_at) : <span className="text-ink-48">never</span>}
                </TableCell>
                <TableCell>
                  {k.revoked ? <Badge variant="err">revoked</Badge> : <Badge variant="ok">active</Badge>}
                </TableCell>
                <TableCell className="whitespace-nowrap text-right">
                  {editing === k.id ? (
                    <>
                      <Button size="sm" onClick={() => saveModels(k.id)}>Save</Button>{" "}
                      <Button size="sm" onClick={() => setEditing(null)}>Cancel</Button>
                    </>
                  ) : k.revoked ? (
                    <span className="text-ink-ter">-</span>
                  ) : (
                    <>
                      <Button size="sm" onClick={() => { setEditing(k.id); setEditModels(k.models || []); }}>
                        Edit
                      </Button>{" "}
                      <Button size="sm" variant="danger" onClick={() => revoke(k)}>
                        Revoke
                      </Button>
                    </>
                  )}
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </Card>
      )}
      <Msg>{error && <span className="text-err">{error}</span>}</Msg>
    </section>
  );
}

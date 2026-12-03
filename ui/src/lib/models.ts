import { useCallback, useSyncExternalStore } from "react";
import { apiGet, apiPost } from "./api";

// Shared GET /api/gateway/models cache - one response feeds the route
// pickers (integration list, per-integration catalog, reasoning lists)
// and the key allowlist suggestions.

export interface ModelEntry {
  id: string;
  reasoning?: string[];
  default_reasoning?: string;
  label?: string;
  released?: string;
  latest?: boolean;
  verified?: boolean;
  [k: string]: unknown;
}

// Per-integration discovery cache metadata from GET /api/gateway/models.
export interface CacheInfo {
  fetched_at: number;
  source: string;
  count: number;
  stale: boolean;
}

export interface RefreshResult {
  integration: string;
  count: number;
  error?: string;
}

interface Snapshot {
  entries: ModelEntry[];
  cache: Record<string, CacheInfo>;
}

let snap: Snapshot = { entries: [], cache: {} };
let loaded = false;
let inflight: Promise<ModelEntry[]> | null = null;
const listeners = new Set<() => void>();

function notify() {
  for (const l of listeners) l();
}

export function refreshModels(force = false): Promise<ModelEntry[]> {
  if (loaded && !force) return Promise.resolve(snap.entries);
  if (inflight) return inflight;
  inflight = apiGet<{ data?: ModelEntry[]; cache?: Record<string, CacheInfo> }>("/api/gateway/models")
    .then((data) => {
      snap = { entries: data.data || [], cache: data.cache || {} };
      loaded = true;
      return snap.entries;
    })
    .catch(() => snap.entries)
    .finally(() => {
      inflight = null;
      notify();
    });
  return inflight;
}

// Re-discover models server-side (POST /api/gateway/models/refresh) for one
// integration or all, then reload the shared list. Listing calls are free
// metadata reads; per-integration failures come back in the result list.
export async function refreshCatalog(integration?: string): Promise<RefreshResult[]> {
  const res = await apiPost<{ results?: RefreshResult[] }>(
    "/api/gateway/models/refresh",
    integration ? { integration } : {},
  );
  await refreshModels(true);
  return res.results || [];
}

export function summarizeRefresh(results: RefreshResult[]): string {
  if (!results.length) return "No integration has a model source to refresh.";
  const failed = results.filter((r) => r.error);
  const ok = results.length - failed.length;
  const detail = failed.map((r) => `${r.integration} (${r.error})`).join(", ");
  return `Refreshed ${ok}${failed.length ? `, failed ${failed.length}: ${detail}` : ""}`;
}

export function useModels(): {
  entries: ModelEntry[];
  ids: string[];
  cache: Record<string, CacheInfo>;
  refresh: (force?: boolean) => Promise<ModelEntry[]>;
} {
  const snapshot = useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    () => snap,
  );
  const refresh = useCallback((force?: boolean) => refreshModels(force), []);
  return {
    entries: snapshot.entries,
    ids: snapshot.entries.map((e) => e.id).filter(Boolean),
    cache: snapshot.cache,
    refresh,
  };
}

import { apiGet } from "./api";
import { refreshModels } from "./models";
import { PROVIDER_TITLE, type AccountView } from "./accounts";

// Client-side index for the header search. Everything comes from
// endpoints the pages already call; it is fetched when the search opens
// and reused for a short while.

export type SearchKind = "Pages" | "Accounts" | "Providers" | "Routes" | "Keys" | "Credentials" | "Models";

export interface SearchItem {
  id: string;
  kind: SearchKind;
  label: string;
  hint?: string;
  // Provider/model id that picks the brand icon.
  icon?: string;
  to: string;
  // data-search-id of the element to scroll to after navigating.
  target?: string;
}

export const KIND_ORDER: SearchKind[] = ["Pages", "Accounts", "Providers", "Routes", "Keys", "Credentials", "Models"];
const GROUP_CAP: Record<SearchKind, number> = {
  Pages: 8, Accounts: 4, Providers: 5, Routes: 5, Keys: 4, Credentials: 4, Models: 5,
};

const TTL_MS = 30_000;
let cache: SearchItem[] = [];
let loadedAt = 0;
let inflight: Promise<SearchItem[]> | null = null;

export function loadSearchItems(): Promise<SearchItem[]> {
  if (Date.now() - loadedAt < TTL_MS) return Promise.resolve(cache);
  if (inflight) return inflight;
  inflight = Promise.allSettled([
    apiGet<{ accounts?: AccountView[] }>("/api/accounts"),
    apiGet<{ providers?: { integration: string; provider: string; kind: string }[] }>("/api/gateway/providers"),
    apiGet<{ aliases?: Record<string, string>; combos?: Record<string, string[]> }>("/api/gateway/routes"),
    apiGet<{ keys?: { id: string; name: string; prefix: string; revoked?: boolean }[] }>("/api/gateway/keys"),
    apiGet<{ integrations?: { id: string; name: string }[] }>("/api/auth"),
    refreshModels(),
  ])
    .then(([acc, prov, routes, keys, auth, models]) => {
      const out: SearchItem[] = [];
      if (acc.status === "fulfilled")
        for (const a of acc.value.accounts ?? [])
          out.push({ id: `acc:${a.provider}:${a.id}`, kind: "Accounts", icon: a.provider, label: a.label, hint: PROVIDER_TITLE[a.provider], to: "/accounts", target: `account:${a.provider}:${a.id}` });
      if (prov.status === "fulfilled")
        for (const p of prov.value.providers ?? [])
          out.push({ id: `prov:${p.integration}`, kind: "Providers", icon: p.integration, label: p.integration, hint: p.kind, to: "/gateway/providers", target: `provider:${p.integration}` });
      if (routes.status === "fulfilled") {
        for (const [name, steps] of Object.entries(routes.value.combos ?? {}))
          out.push({ id: `combo:${name}`, kind: "Routes", label: name, hint: `dynamic · ${steps.length} steps`, to: "/gateway/routes", target: `route:combo:${name}` });
        for (const [name, sel] of Object.entries(routes.value.aliases ?? {}))
          out.push({ id: `alias:${name}`, kind: "Routes", icon: sel, label: name, hint: `alias → ${sel}`, to: "/gateway/routes", target: `route:alias:${name}` });
      }
      if (keys.status === "fulfilled")
        for (const k of keys.value.keys ?? [])
          out.push({ id: `key:${k.id}`, kind: "Keys", label: k.name || k.prefix, hint: k.revoked ? `${k.prefix} · revoked` : k.prefix, to: "/keys", target: `key:${k.id}` });
      if (auth.status === "fulfilled")
        for (const c of auth.value.integrations ?? [])
          out.push({ id: `cred:${c.id}`, kind: "Credentials", icon: c.id, label: c.name, hint: c.id, to: "/gateway/providers?status=all", target: `credential:${c.id}` });
      if (models.status === "fulfilled")
        for (const m of models.value.filter((m) => m.id.includes("/")))
          out.push({ id: `model:${m.id}`, kind: "Models", icon: m.id, label: m.id, to: "/gateway/routes" });
      cache = out;
      loadedAt = Date.now();
      return out;
    })
    .finally(() => {
      inflight = null;
    });
  return inflight;
}

// Every whitespace-separated term must appear; label hits outrank hint
// hits and prefix hits outrank substring hits.
const flat = (s: string) => s.toLowerCase().replace(/[\-._/]+/g, "-");

function score(item: SearchItem, terms: string[]): number {
  const label = flat(item.label);
  const hay = `${label} ${flat(item.hint ?? "")}`;
  let total = 0;
  for (const t of terms) {
    if (!hay.includes(t)) return -1;
    total += label.startsWith(t) ? 3 : label.includes(t) ? 2 : 1;
  }
  return total;
}

// Grouped, capped results in KIND_ORDER. An empty query lists pages only.
export function searchItems(items: SearchItem[], query: string): SearchItem[] {
  const terms = query.split(/\s+/).map(flat).filter(Boolean);
  if (!terms.length) return items.filter((i) => i.kind === "Pages");
  const out: SearchItem[] = [];
  for (const kind of KIND_ORDER) {
    out.push(
      ...items
        .filter((i) => i.kind === kind)
        .map((i) => [i, score(i, terms)] as const)
        .filter(([, s]) => s >= 0)
        .sort((a, b) => b[1] - a[1])
        .slice(0, GROUP_CAP[kind])
        .map(([i]) => i),
    );
  }
  return out;
}

// Scrolls to and flashes the matching element once the destination page
// has rendered it; gives up after a couple of seconds.
export function reveal(target: string) {
  const started = performance.now();
  const tick = () => {
    const el = document.querySelector<HTMLElement>(`[data-search-id="${CSS.escape(target)}"]`);
    if (el) {
      el.scrollIntoView({ block: "center", behavior: "smooth" });
      el.classList.remove("search-hit");
      void el.offsetWidth;
      el.classList.add("search-hit");
      return;
    }
    if (performance.now() - started < 2500) requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
}

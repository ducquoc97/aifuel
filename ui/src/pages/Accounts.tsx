import { useCallback, useEffect, useState, type ReactNode } from "react";
import { toast } from "sonner";
import { Plus, RefreshCw } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Monogram } from "@/components/Monogram";
import { WindowRow, anchorPeriod } from "@/components/WindowRow";
import { apiGet, apiPost } from "@/lib/api";
import {
  PROVIDER_TITLE,
  type AccountView,
  type AccountWindow,
  type AccountsResponse,
} from "@/lib/accounts";
import { cn } from "@/lib/utils";

// Accounts page: every Claude Code / Codex CLI / GitHub Copilot login with its quota,
// mirroring `aifuel account list|switch|remove|add`, plus read-only quota
// for providers that have no multi-account feature. The responses never
// carry credentials; switching rewrites the default login on disk.

interface SwitchResult {
  switched: boolean;
  label: string;
  live_reload: boolean;
  resume: string;
}

interface RefreshResult {
  account: AccountView;
  refreshed: boolean;
  retry_after: number;
}

// The default-login / single-account view from /api/usage.
interface UsageProvider {
  key: string;
  name: string;
  plan?: string | null;
  source?: string;
  detail?: string | null;
  windows?: AccountWindow[];
}

const PROVIDERS = ["claude", "codex", "copilot"] as const;
type Multi = (typeof PROVIDERS)[number];
const OTHER_PREVIEW = 3;

interface RefreshState {
  loading: boolean;
  until: number;
}

// Pinned first so the active account never moves with the sort.
const activeFirst = (list: AccountView[]) =>
  list
    .slice()
    .sort((a, b) => Number(b.active) - Number(a.active) || a.label.localeCompare(b.label));

function RowShell({ searchId, active, children }: { searchId: string; active?: boolean; children: ReactNode }) {
  return (
    <div
      data-search-id={searchId}
      data-active={active ? "true" : undefined}
      className={cn(
        "rounded-[14px] border-[0.5px] bg-canvas px-4 py-3.5",
        active ? "border-ink ring-1 ring-ink" : "border-line",
      )}
    >
      {children}
    </div>
  );
}

function Plan({ plan }: { plan?: string | null }) {
  return plan ? <Badge>{plan.charAt(0).toUpperCase() + plan.slice(1)}</Badge> : null;
}

function Windows({ windows, detail }: { windows: AccountWindow[]; detail?: string | null }) {
  const anchor = anchorPeriod(windows);
  return (
    <>
      {detail && <div className="mt-2 text-[13px] text-ink-48">{detail}</div>}
      {windows.length > 0 && <hr className="my-3 h-px border-none bg-hairline" />}
      {windows.map((w, i) => (
        <WindowRow key={i} w={w} isAnchor={w.period === anchor} />
      ))}
    </>
  );
}

function RefreshButton({ label, state, now, onClick }: { label: string; state?: RefreshState; now: number; onClick: () => void }) {
  const left = state ? Math.ceil((state.until - now) / 1000) : 0;
  const cooling = left > 0;
  const why = cooling ? `Just refreshed. Next refresh in ${left}s.` : "Re-read quota and reset times";
  return (
    <span title={why}>
      <Button
        className="min-w-[88px] tabular-nums"
        disabled={state?.loading || cooling}
        onClick={onClick}
        aria-label={cooling ? `Refresh ${label} available in ${left} seconds` : `Refresh ${label}`}
      >
        <RefreshCw className={cn(state?.loading && "animate-spin")} />
        {cooling ? `${left}s` : "Refresh"}
      </Button>
    </span>
  );
}

function AccountRow({
  a,
  busy,
  refresh,
  now,
  onSwitch,
  onRemove,
  onRefresh,
}: {
  a: AccountView;
  busy: boolean;
  refresh?: RefreshState;
  now: number;
  onSwitch: () => void;
  onRemove: () => void;
  onRefresh: () => void;
}) {
  return (
    <RowShell searchId={`account:${a.provider}:${a.id}`} active={a.active}>
      <div className="flex flex-wrap items-center gap-2">
        <span className={cn("text-[14px] tracking-[-0.011em]", a.active ? "font-bold" : "font-semibold")}>{a.label}</span>
        {a.active && <Badge className="bg-ink text-canvas">Active</Badge>}
        <Plan plan={a.plan} />
        {!a.ok && <Badge variant="err">Error</Badge>}
        <span className="text-xs text-ink-48">{a.id}</span>
        <span className="ml-auto flex gap-2">
          <RefreshButton label={a.label} state={refresh} now={now} onClick={onRefresh} />
          <Button
            disabled={busy || a.active}
            onClick={onSwitch}
            aria-label={a.active ? `${a.label} is active` : `Switch to ${a.label}`}
            title={a.active ? "Already the default login" : undefined}
          >
            Switch
          </Button>
          <Button variant="danger" disabled={busy} onClick={onRemove} aria-label={`Remove ${a.label}`}>
            Remove
          </Button>
        </span>
      </div>
      <Windows windows={a.windows} detail={a.detail} />
    </RowShell>
  );
}

// The CLI's current login when no saved account matches it.
function UnsavedRow({ p, busy, onAdd }: { p: UsageProvider; busy: boolean; onAdd: () => void }) {
  return (
    <RowShell searchId={`account:${p.key}:unsaved`} active>
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-[14px] font-bold tracking-[-0.011em]">Current login</span>
        <Badge className="bg-ink text-canvas">Active (not saved)</Badge>
        <Plan plan={p.plan} />
        {p.source !== "live" && <Badge variant="err">Error</Badge>}
        <span className="ml-auto flex gap-2">
          <Button disabled={busy} onClick={onAdd} aria-label={`Add current ${p.name} login`}>
            <Plus />
            Add
          </Button>
        </span>
      </div>
      <Windows windows={p.windows ?? []} detail={p.detail} />
    </RowShell>
  );
}

// Providers with a single login: quota only, nothing to switch.
function ProviderRow({ p }: { p: UsageProvider }) {
  const [all, setAll] = useState(false);
  const windows = p.windows ?? [];
  const shown = all ? windows : windows.slice(0, OTHER_PREVIEW);
  return (
    <RowShell searchId={`account:${p.key}`}>
      <div className="flex flex-wrap items-center gap-2">
        <Monogram name={p.key} size="inline" />
        <span className="text-[14px] font-semibold tracking-[-0.011em]">{p.name}</span>
        <Plan plan={p.plan} />
        <Badge variant={p.source === "live" ? "ok" : "err"}>{p.source === "live" ? "Live" : "Error"}</Badge>
      </div>
      <Windows windows={shown} detail={p.detail} />
      {windows.length > OTHER_PREVIEW && (
        <button
          className="mt-3.5 flex w-full items-center justify-center gap-1.5 rounded-lg bg-ink/[0.04] py-2 text-[12.5px] font-medium text-accent transition-colors hover:bg-ink/[0.06]"
          onClick={() => setAll((v) => !v)}
          aria-expanded={all}
        >
          {all ? "Show less" : `Show all ${windows.length}`}
        </button>
      )}
    </RowShell>
  );
}

export default function Accounts() {
  const [accounts, setAccounts] = useState<AccountView[] | null>(null);
  const [usage, setUsage] = useState<UsageProvider[]>([]);
  const [busy, setBusy] = useState(false);
  const [refreshing, setRefreshing] = useState<Record<string, RefreshState>>({});
  const [now, setNow] = useState(() => Date.now());

  const cooling = Object.values(refreshing).some((s) => s.until > now);
  useEffect(() => {
    if (!cooling) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [cooling]);

  const load = useCallback(async () => {
    const [acc, use] = await Promise.allSettled([
      apiGet<AccountsResponse>("/api/accounts"),
      apiGet<{ providers?: UsageProvider[] }>("/api/usage"),
    ]);
    if (use.status === "fulfilled") setUsage(use.value.providers ?? []);
    if (acc.status === "fulfilled") setAccounts(acc.value.accounts);
    else {
      toast.error(acc.reason?.message ?? "Could not load accounts");
      setAccounts((prev) => prev ?? []);
    }
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  const run = async <T,>(path: string, body: unknown, done: (r: T) => void) => {
    setBusy(true);
    try {
      done((await apiPost(path, body)) as T);
    } catch (e) {
      toast.error((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  // The switch only moves the default login: flip the flags in place
  // instead of reloading, so the badge moves without a skeleton.
  const switchTo = (a: AccountView) =>
    run("/api/accounts/switch", { provider: a.provider, id: a.id }, (r: SwitchResult) => {
      setAccounts((prev) => (prev ?? []).map((x) => (x.provider === a.provider ? { ...x, active: x.id === a.id } : x)));
      toast.success(r.live_reload ? `Switched to ${r.label}.` : `Switched to ${r.label}. Restart, then run: ${r.resume}`);
    });

  const remove = (a: AccountView) => {
    if (!window.confirm(`Remove ${a.label}? Its CLI login stays.`)) return;
    run("/api/accounts/remove", { provider: a.provider, id: a.id }, () => {
      setAccounts((prev) => (prev ?? []).filter((x) => !(x.provider === a.provider && x.id === a.id)));
      toast.success(`Removed ${a.label}.`);
    });
  };

  const snapshot = (provider: Multi) =>
    run("/api/accounts/add", { provider }, (r: { label: string }) => {
      toast.success(`Saved ${r.label}.`);
      load();
    });

  const refresh = async (a: AccountView) => {
    const key = `${a.provider}:${a.id}`;
    setRefreshing((s) => ({ ...s, [key]: { loading: true, until: s[key]?.until ?? 0 } }));
    let until = 0;
    try {
      const r = await apiPost<RefreshResult>("/api/accounts/refresh", { provider: a.provider, id: a.id });
      setAccounts((prev) => (prev ?? []).map((x) => (x.provider === a.provider && x.id === a.id ? r.account : x)));
      until = Date.now() + r.retry_after * 1000;
      setNow(Date.now());
    } catch (e) {
      toast.error((e as Error).message);
    }
    setRefreshing((s) => ({ ...s, [key]: { loading: false, until } }));
  };

  const others = usage.filter((p) => !(PROVIDERS as readonly string[]).includes(p.key));

  return (
    <div className="flex flex-col gap-6 pb-10">
      {accounts === null && <div className="skel h-[222px] rounded-[14px]" role="status" aria-label="Loading accounts" />}
      {accounts !== null &&
        PROVIDERS.map((provider) => {
          const own = activeFirst(accounts.filter((a) => a.provider === provider));
          const active = own.find((a) => a.active);
          const unsaved = active ? undefined : usage.find((p) => p.key === provider);
          return (
            <section key={provider} aria-label={`${PROVIDER_TITLE[provider]} accounts`}>
              <div className="mb-3 flex min-h-8 items-center gap-2.5 text-[15px] font-semibold tracking-[-0.011em]">
                <Monogram name={provider} />
                <span className="whitespace-nowrap">{PROVIDER_TITLE[provider]}</span>
                {(active || unsaved) && (
                  <span className="min-w-0 truncate text-xs font-normal text-ink-48" title={active ? active.label : "not saved"}>
                    Active: <span className="font-semibold text-ink">{active ? active.label : "not saved"}</span>
                  </span>
                )}
                <Button
                  className="ml-auto"
                  disabled={busy}
                  onClick={() => snapshot(provider)}
                  aria-label={`Snapshot current ${PROVIDER_TITLE[provider]} login`}
                  title="Save the current CLI login as an account"
                >
                  <Plus />
                  Snapshot
                </Button>
              </div>
              <div className="flex flex-col gap-3">
                {unsaved && <UnsavedRow p={unsaved} busy={busy} onAdd={() => snapshot(provider)} />}
                {!unsaved && own.length === 0 && (
                  <div className="rounded-[14px] border-[0.5px] border-line bg-canvas px-4 py-5 text-[13px] text-ink-48">
                    No accounts yet.
                  </div>
                )}
                {own.map((a) => (
                  <AccountRow
                    key={a.id}
                    a={a}
                    busy={busy}
                    now={now}
                    refresh={refreshing[`${a.provider}:${a.id}`]}
                    onSwitch={() => switchTo(a)}
                    onRemove={() => remove(a)}
                    onRefresh={() => refresh(a)}
                  />
                ))}
              </div>
            </section>
          );
        })}
      {accounts !== null && others.length > 0 && (
        <section aria-label="Other providers">
          <div className="mb-3 flex min-h-8 items-center text-[15px] font-semibold tracking-[-0.011em]">Other providers</div>
          <div className="flex flex-col gap-3">
            {others.map((p) => (
              <ProviderRow key={p.key} p={p} />
            ))}
          </div>
        </section>
      )}
    </div>
  );
}

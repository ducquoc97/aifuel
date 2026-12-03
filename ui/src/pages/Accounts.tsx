import { useCallback, useEffect, useLayoutEffect, useState } from "react";
import { toast } from "sonner";
import { Eye, EyeOff, Plus, Repeat, RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { useHeaderActions } from "@/components/AppShell";
import { Monogram } from "@/components/Monogram";
import { usePrivacy } from "@/lib/privacy";
import { apiGet, apiPost, apiPut } from "@/lib/api";
import { PROVIDER_TITLE, type AccountView, type AccountsResponse, type AutoSettings } from "@/lib/accounts";
import { cn } from "@/lib/utils";
import {
  AccountRow,
  EmptyCard,
  ProviderRow,
  Region,
  ConfirmDialog,
  UnsavedRow,
  coveredLimits,
  type UsageProvider,
} from "./AccountParts";
import { AddAccountDialog } from "./AddAccountDialog";
import { AutoSwitchDialog, type AutoDraft } from "./AutoSwitch";
import { autoNote } from "@/lib/autoNote";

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

interface RefreshAllResult {
  accounts: AccountView[];
  retry_after: number;
}

interface ResetResult {
  account: AccountView;
  outcome: "reset" | "nothingToReset" | "noCredit" | "alreadyRedeemed";
}

const RESET_OUTCOME: Record<ResetResult["outcome"], string> = {
  reset: "Reset used.",
  nothingToReset: "Your usage does not need a reset right now.",
  noCredit: "No reset left on this account.",
  alreadyRedeemed: "This reset was already used.",
};

const PROVIDERS = ["claude", "codex", "copilot"] as const;
type Multi = (typeof PROVIDERS)[number];

interface RefreshState {
  loading: boolean;
  until: number;
}

// Nothing lives in the page flow: the shared Refresh sits in the shell header.
function RefreshAll({ state, now, onClick }: { state: RefreshState; now: number; onClick: () => void }) {
  const left = Math.ceil((state.until - now) / 1000);
  const cooling = left > 0;
  const why = cooling ? `Just refreshed. Next refresh in ${left}s.` : "Re-read quota and reset times for every account";
  return (
    <span title={why}>
      <Button
        className="min-w-[88px] max-sm:min-w-[60px] border-[0.5px] border-line bg-transparent tabular-nums text-ink hover:bg-ink/[0.06]"
        disabled={state.loading || cooling}
        onClick={onClick}
        aria-label={cooling ? `Refresh all accounts available in ${left} seconds` : "Refresh all accounts"}
      >
        <RefreshCw className={cn(state.loading && "animate-spin")} />
        {cooling ? `${left}s` : <span className="max-sm:sr-only">Refresh</span>}
      </Button>
    </span>
  );
}

function PrivacyToggle() {
  const { hidden, toggle } = usePrivacy();
  const Icon = hidden ? EyeOff : Eye;
  return (
    <Button
      size="icon"
      className="size-8"
      onClick={toggle}
      aria-pressed={hidden}
      aria-label={hidden ? "Show emails and account ids" : "Hide emails and account ids"}
      title={hidden ? "Show emails and account ids" : "Hide emails and account ids"}
    >
      <Icon className="size-4" />
    </Button>
  );
}

// Pinned first so the active account never moves with the sort.
const activeFirst = (list: AccountView[]) =>
  list
    .slice()
    .sort((a, b) => Number(b.active) - Number(a.active) || a.label.localeCompare(b.label));

export default function Accounts() {
  const [accounts, setAccounts] = useState<AccountView[] | null>(null);
  const [usage, setUsage] = useState<UsageProvider[]>([]);
  const [busy, setBusy] = useState(false);
  const [adding, setAdding] = useState<Multi | null>(null);
  const [auto, setAuto] = useState<AutoSettings | null>(null);
  const [autoInterval, setAutoInterval] = useState(30);
  const [editingAuto, setEditingAuto] = useState<Multi | null>(null);
  const [pendingReset, setPendingReset] = useState<AccountView | null>(null);
  const [refreshing, setRefreshing] = useState<RefreshState>({ loading: false, until: 0 });
  const [now, setNow] = useState(() => Date.now());
  const { setActions } = useHeaderActions();
  const { mask } = usePrivacy();

  const cooling = refreshing.until > now;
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
    if (acc.status === "fulfilled") {
      setAccounts(acc.value.accounts);
      setAuto(acc.value.auto);
      setAutoInterval(acc.value.auto_interval_seconds);
    } else {
      toast.error(acc.reason?.message ?? "Could not load accounts");
      setAccounts((prev) => prev ?? []);
    }
  }, []);

  useEffect(() => {
    load();
    // The rotator acts on its own, so pick up its switches without a reload.
    const t = setInterval(() => !document.hidden && load(), 30_000);
    return () => clearInterval(t);
  }, [load]);

  const saveAuto = (provider: Multi, draft: AutoDraft) =>
    run(`/api/accounts/auto/${provider}`, draft, (r: Pick<AccountsResponse, "auto" | "auto_interval_seconds">) => {
      setAuto(r.auto);
      setAutoInterval(r.auto_interval_seconds);
      setEditingAuto(null);
      toast.success(draft.enabled ? "Auto-switch on." : "Auto-switch off.");
    }, apiPut);

  const run = async <T,>(
    path: string,
    body: unknown,
    done: (r: T) => void,
    send: (path: string, body: unknown) => Promise<unknown> = apiPost,
  ) => {
    setBusy(true);
    try {
      done((await send(path, body)) as T);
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
      const who = mask(r.label);
      toast.success(r.live_reload ? `Switched to ${who}.` : `Switched to ${who}. Restart, then run: ${r.resume}`);
    });

  const remove = (a: AccountView) => {
    if (!window.confirm(`Remove ${mask(a.label)}? Its CLI login stays.`)) return;
    run("/api/accounts/remove", { provider: a.provider, id: a.id }, () => {
      setAccounts((prev) => (prev ?? []).filter((x) => !(x.provider === a.provider && x.id === a.id)));
      toast.success(`Removed ${mask(a.label)}.`);
    });
  };

  const snapshot = (provider: Multi) =>
    run("/api/accounts/add", { provider }, (r: { label: string; outcome?: string }) => {
      setAdding(null);
      toast.success(r.outcome === "Refreshed" ? `${mask(r.label)} is already saved.` : `Saved ${mask(r.label)}.`);
      load();
    });

  // One read-only call for every account; the server keeps each account's
  // cooldown and the Claude usage cache, so spam clicks never reach upstream.
  const refreshAll = useCallback(async () => {
    setRefreshing((s) => ({ ...s, loading: true }));
    let until = 0;
    try {
      const [r, use] = await Promise.all([
        apiPost<RefreshAllResult>("/api/accounts/refresh-all", {}),
        apiGet<{ providers?: UsageProvider[] }>("/api/usage").catch(() => null),
      ]);
      setAccounts(r.accounts);
      if (use) setUsage(use.providers ?? []);
      until = Date.now() + r.retry_after * 1000;
      setNow(Date.now());
    } catch (e) {
      toast.error((e as Error).message);
    }
    setRefreshing({ loading: false, until });
  }, []);

  useLayoutEffect(() => {
    setActions(
      <>
        <PrivacyToggle />
        <RefreshAll state={refreshing} now={now} onClick={refreshAll} />
      </>,
    );
    return () => setActions(null);
  }, [setActions, refreshing, now, refreshAll]);

  // One key per confirm click: a retried request for the same click can never spend a second reset.
  const confirmReset = () => {
    const a = pendingReset;
    if (!a) return;
    const credits = (a.reset_credits?.credits ?? []).filter((c) => c.id);
    const next = credits.sort((x, y) => (x.expires_at ?? Infinity) - (y.expires_at ?? Infinity))[0];
    setPendingReset(null);
    run(
      "/api/accounts/reset",
      { id: a.id, credit_id: next?.id ?? null, idempotency_key: crypto.randomUUID() },
      (r: ResetResult) => {
        setAccounts((prev) => (prev ?? []).map((x) => (x.provider === a.provider && x.id === a.id ? r.account : x)));
        const fn = r.outcome === "reset" ? toast.success : toast.error;
        fn(r.outcome === "reset" ? `Reset used on ${mask(a.label)}.` : RESET_OUTCOME[r.outcome]);
      },
    );
  };

  const others = usage.filter((p) => !(PROVIDERS as readonly string[]).includes(p.key));

  return (
    <div className="flex flex-col gap-10 pb-10">
      {accounts === null && <div className="skel h-[222px] rounded-[18px]" role="status" aria-label="Loading accounts" />}
      {accounts !== null &&
        PROVIDERS.map((provider) => {
          const own = activeFirst(accounts.filter((a) => a.provider === provider));
          const unsaved = own.some((a) => a.active) ? undefined : usage.find((p) => p.key === provider);
          return (
            <Region
              key={provider}
              label={`${PROVIDER_TITLE[provider]} accounts`}
              icon={<Monogram name={provider} />}
              title={PROVIDER_TITLE[provider]}
              note={
                !unsaved && auto
                  ? autoNote(auto[provider], own.length, mask, provider !== "claude")
                  : undefined
              }
              action={
                !unsaved && (
                  <>
                    <Button
                      variant="ghost"
                      className="w-[124px]"
                      disabled={busy || !auto}
                      onClick={() => setEditingAuto(provider)}
                      aria-label={`Auto-switch ${PROVIDER_TITLE[provider]} accounts`}
                      title="Switch accounts automatically when one runs low"
                    >
                      <Repeat />
                      Auto-switch
                    </Button>
                    <Button
                      variant="ghost"
                      className="w-[124px]"
                      disabled={busy}
                      onClick={() => setAdding(provider)}
                      aria-label={`Add ${PROVIDER_TITLE[provider]} account`}
                      title="Add an account"
                    >
                      <Plus />
                      Add
                    </Button>
                  </>
                )
              }
            >
              {unsaved && <UnsavedRow p={unsaved} busy={busy} onAdd={() => snapshot(provider)} />}
              {!unsaved && own.length === 0 && <EmptyCard>No accounts yet.</EmptyCard>}
              {own.map((a) => (
                <AccountRow
                  key={a.id}
                  a={a}
                  busy={busy}
                  onSwitch={() => switchTo(a)}
                  onRemove={() => remove(a)}
                  onUseReset={() => setPendingReset(a)}
                />
              ))}
            </Region>
          );
        })}
      {adding && (
        <AddAccountDialog
          provider={adding}
          busy={busy}
          onClose={() => setAdding(null)}
          onAdded={load}
          onSaveCurrent={() => snapshot(adding)}
        />
      )}
      {editingAuto && auto && (
        <AutoSwitchDialog
          title={PROVIDER_TITLE[editingAuto]}
          accounts={activeFirst(accounts?.filter((a) => a.provider === editingAuto) ?? [])}
          auto={auto[editingAuto]}
          intervalSeconds={autoInterval}
          busy={busy}
          mask={mask}
          onSave={(draft) => saveAuto(editingAuto, draft)}
          onCancel={() => setEditingAuto(null)}
        />
      )}
      {pendingReset && (
        <ConfirmDialog
          title={`Use 1 reset on ${mask(pendingReset.label)}?`}
          confirmLabel="Use reset"
          busy={busy}
          onConfirm={confirmReset}
          onCancel={() => setPendingReset(null)}
        >
          Restores {coveredLimits(pendingReset).join(", ") || "the covered limits"} to 100%. One reset will be
          consumed and cannot be undone.
        </ConfirmDialog>
      )}
      {accounts !== null && others.length > 0 && (
        <Region quiet label="Other providers" title="Other providers">
          {others.map((p) => (
            <ProviderRow key={p.key} p={p} />
          ))}
        </Region>
      )}
    </div>
  );
}

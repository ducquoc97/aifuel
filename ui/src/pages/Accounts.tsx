import { useCallback, useEffect, useState } from "react";
import { toast } from "sonner";
import { Plus } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Monogram } from "@/components/Monogram";
import { apiGet, apiPost } from "@/lib/api";
import {
  PROVIDER_TITLE,
  type AccountView,
  type AccountsResponse,
} from "@/lib/accounts";
import { WindowRow, anchorPeriod } from "@/pages/Usage";

// Accounts page: every registered Claude Code / Codex CLI / GitHub Copilot login with its
// quota, mirroring `aifuel account list|switch|remove|add`. The responses
// never carry credentials; switching rewrites the default login on disk.

interface SwitchResult {
  switched: boolean;
  label: string;
  live_reload: boolean;
  resume: string;
}

const PROVIDERS = ["claude", "codex", "copilot"] as const;

function AccountRow({
  a,
  busy,
  onSwitch,
  onRemove,
}: {
  a: AccountView;
  busy: boolean;
  onSwitch: () => void;
  onRemove: () => void;
}) {
  const anchor = anchorPeriod(a.windows);
  return (
    <div data-search-id={`account:${a.provider}:${a.id}`} className="rounded-[14px] border-[0.5px] border-line bg-canvas px-4 py-3.5">
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-[14px] font-semibold tracking-[-0.011em]">{a.label}</span>
        {a.active && <Badge variant="ok">Active</Badge>}
        {a.plan && <Badge>{a.plan.charAt(0).toUpperCase() + a.plan.slice(1)}</Badge>}
        {!a.ok && <Badge variant="err">Error</Badge>}
        <span className="text-xs text-ink-48">{a.id}</span>
        <span className="ml-auto flex gap-2">
          {!a.active && (
            <Button disabled={busy} onClick={onSwitch} aria-label={`Switch to ${a.label}`}>
              Switch
            </Button>
          )}
          <Button variant="danger" disabled={busy} onClick={onRemove} aria-label={`Remove ${a.label}`}>
            Remove
          </Button>
        </span>
      </div>
      {a.detail && (
        <div className="mt-2 text-[13px] text-ink-48">{a.detail}</div>
      )}
      {a.windows.length > 0 && <hr className="my-3 h-px border-none bg-hairline" />}
      {a.windows.map((w, i) => (
        <WindowRow key={i} w={w} isAnchor={w.period === anchor} />
      ))}
    </div>
  );
}

export default function Accounts() {
  const [accounts, setAccounts] = useState<AccountView[] | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async (force: boolean) => {
    try {
      const r = await apiGet<AccountsResponse>("/api/accounts" + (force ? "?force=1" : ""));
      setAccounts(r.accounts);
    } catch (e) {
      toast.error((e as Error).message);
      setAccounts((prev) => prev ?? []);
    }
  }, []);

  useEffect(() => {
    load(false);
  }, [load]);

  const mutate = async (path: string, body: unknown, done: (r: never) => string) => {
    setBusy(true);
    try {
      const r = await apiPost(path, body);
      toast.success(done(r as never));
      await load(true);
    } catch (e) {
      toast.error((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const switchTo = (a: AccountView) =>
    mutate("/api/accounts/switch", { provider: a.provider, id: a.id }, (r: SwitchResult) =>
      r.live_reload
        ? `Switched to ${r.label}.`
        : `Switched to ${r.label}. Restart, then run: ${r.resume}`,
    );

  const remove = (a: AccountView) => {
    if (!window.confirm(`Remove ${a.label}? Its CLI login stays.`)) return;
    mutate("/api/accounts/remove", { provider: a.provider, id: a.id }, () => `Removed ${a.label}.`);
  };

  const snapshot = (provider: (typeof PROVIDERS)[number]) =>
    mutate("/api/accounts/add", { provider }, (r: { label: string }) => `Saved ${r.label}.`);

  return (
    <div className="flex flex-col gap-6 pb-10">
      {/* Later sections wait for data so a late list cannot push them down. */}
      {PROVIDERS.filter((_, i) => accounts !== null || i === 0).map((provider) => {
        const own = (accounts ?? []).filter((a) => a.provider === provider);
        return (
          <section key={provider} aria-label={`${PROVIDER_TITLE[provider]} accounts`}>
            <div className="mb-3 flex items-center gap-2.5 text-[15px] font-semibold tracking-[-0.011em]">
              <Monogram name={provider} />
              {PROVIDER_TITLE[provider]}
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
              {accounts === null && <div className="skel h-[222px] rounded-[14px]" role="status" aria-label="Loading accounts" />}
              {accounts !== null && own.length === 0 && (
                <div className="rounded-[14px] border-[0.5px] border-line bg-canvas px-4 py-5 text-[13px] text-ink-48">
                  No accounts yet.
                </div>
              )}
              {own.map((a) => (
                <AccountRow
                  key={a.id}
                  a={a}
                  busy={busy}
                  onSwitch={() => switchTo(a)}
                  onRemove={() => remove(a)}
                />
              ))}
            </div>
          </section>
        );
      })}
    </div>
  );
}

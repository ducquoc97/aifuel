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
  managed_followed: boolean;
  managed_pending: boolean;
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
    <div className="rounded-[14px] border-[0.5px] border-line bg-canvas px-4 py-3.5">
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-[14px] font-semibold tracking-[-0.011em]">{a.label}</span>
        {a.active && <Badge variant="ok">Active</Badge>}
        {a.plan && <Badge>{a.plan.charAt(0).toUpperCase() + a.plan.slice(1)}</Badge>}
        {!a.ok && <Badge variant="err">Unavailable</Badge>}
        <span className="text-xs text-ink-ter">{a.id}</span>
        <span className="ml-auto flex gap-2">
          {!a.active && (
            <Button disabled={busy} onClick={onSwitch} aria-label={`Switch to ${a.label}`}>
              Switch
            </Button>
          )}
          <Button disabled={busy} onClick={onRemove} aria-label={`Remove ${a.label}`}>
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

  const mutate = async (
    path: string,
    body: Record<string, unknown>,
    done: (r: never) => string,
    skipCheck?: string,
  ): Promise<void> => {
    setBusy(true);
    try {
      const r = await apiPost(path, body);
      toast.success(done(r as never));
      await load(true);
    } catch (e) {
      const message = (e as Error).message;
      // The server refuses a Claude switch while Claude runs. Skipping that
      // check is the user's explicit choice, shown with the server's reason.
      if (skipCheck && message.includes("--offline-confirmed")
        && window.confirm(`${message}\n\n${skipCheck}`)) {
        return await mutate(path, { ...body, offline_confirmed: true }, done);
      }
      toast.error(message);
    } finally {
      setBusy(false);
    }
  };

  const switchTo = (a: AccountView) => {
    const body = { provider: a.provider, id: a.id, selection: a.selection };
    return mutate("/api/accounts/switch", body, (r: SwitchResult) =>
      a.provider === "claude"
        ? `Default Claude Code login is now ${r.label}. You can restart Claude Code.`
        : r.managed_pending
        ? `Default ${PROVIDER_TITLE[a.provider]} login is now ${r.label}. The managed Codex switch is still in progress.`
        : r.managed_followed
        ? `Default ${PROVIDER_TITLE[a.provider]} login is now ${r.label}. Managed Codex sessions can reconnect.`
        : r.live_reload
        ? `Default ${PROVIDER_TITLE[a.provider]} login is now ${r.label}. Running sessions pick it up on their next request.`
        : `Default ${PROVIDER_TITLE[a.provider]} login is now ${r.label}. Restart running sessions and continue with: ${r.resume}`,
      a.provider === "claude"
        ? `Switch to ${a.label} anyway? Only do this if Claude and every other process that writes its login is stopped.`
        : undefined,
    );
  };

  const remove = (a: AccountView) => {
    const retained = a.provider === "codex"
      ? "Codex logins, including any managed login, remain on disk."
      : "The login itself stays in its CLI.";
    if (!window.confirm(`Remove ${a.label} from aifuel? ${retained}`)) return;
    mutate("/api/accounts/remove", { provider: a.provider, id: a.id }, () => `Removed ${a.label}.`);
  };

  const snapshot = (provider: (typeof PROVIDERS)[number]) =>
    mutate("/api/accounts/add", { provider }, (r: { label: string }) => `Saved ${r.label}.`);

  return (
    <div className="flex flex-col gap-6 pb-10">
      <p className="m-0 max-w-[640px] text-[13px] leading-[1.45] text-ink-48">
        Switching rewrites the default login. Stop Claude Code and all other processes that write its login before switching Claude accounts.
        Managed Codex sessions can reconnect after a switch. Other Codex and Copilot sessions need a restart
        (<code>codex resume --last</code>, <code>copilot --continue</code>). To run another account side by side without touching the default,
        use <code>aifuel account run ID -- claude</code>.
      </p>
      {PROVIDERS.map((provider) => {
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
              >
                <Plus />
                Snapshot current login
              </Button>
            </div>
            <div className="flex flex-col gap-3">
              {accounts === null && <div className="text-[13px] text-ink-ter">Loading...</div>}
              {accounts !== null && own.length === 0 && (
                <div className="rounded-[14px] border-[0.5px] border-line bg-canvas px-4 py-5 text-[13px] text-ink-48">
                  No accounts yet. Sign in with the CLI, then snapshot the current login.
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

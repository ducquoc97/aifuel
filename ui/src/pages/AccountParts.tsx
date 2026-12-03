import { useState, type ReactNode } from "react";
import { Plus } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Monogram } from "@/components/Monogram";
import { WindowRow, anchorPeriod } from "@/components/WindowRow";
import { fmtDate } from "@/lib/format";
import { needsReset, remaining, type AccountView, type AccountWindow } from "@/lib/accounts";
import { cn } from "@/lib/utils";

// The default-login / single-account view from /api/usage.
export interface UsageProvider {
  key: string;
  name: string;
  plan?: string | null;
  source?: string;
  detail?: string | null;
  windows?: AccountWindow[];
}

const OTHER_PREVIEW = 3;

// One panel per provider: header on top, account cards nested below.
export function Region({
  label,
  icon,
  title,
  meta,
  action,
  children,
}: {
  label: string;
  icon?: ReactNode;
  title: string;
  meta?: ReactNode;
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section
      aria-label={label}
      className="rounded-[18px] border-[0.5px] border-line bg-parchment p-5 max-sm:p-3"
    >
      <div className="mb-4 flex min-h-8 items-center gap-2.5 text-[15px] font-semibold tracking-[-0.011em]">
        {icon}
        <span className="whitespace-nowrap">{title}</span>
        {meta}
        {action && <span className="ml-auto shrink-0">{action}</span>}
      </div>
      <div className="flex flex-col gap-3">{children}</div>
    </section>
  );
}

export function EmptyCard({ children }: { children: ReactNode }) {
  return (
    <div className="rounded-[14px] border-[0.5px] border-line bg-canvas px-4 py-5 text-[13px] text-ink-48">
      {children}
    </div>
  );
}

function RowShell({ searchId, active, children }: { searchId: string; active?: boolean; children: ReactNode }) {
  return (
    <div
      data-search-id={searchId}
      data-active={active ? "true" : undefined}
      className={cn(
        "rounded-[14px] border-[0.5px] bg-canvas px-4 py-3.5 max-sm:px-3",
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

// Banked Codex usage-limit resets. A reset restores every covered allowance
// below 100% and is consumed, so the button stays off until one is below 80%.
function ResetNote({
  a,
  busy,
  onUse,
}: {
  a: AccountView;
  busy: boolean;
  onUse: () => void;
}) {
  const rc = a.reset_credits;
  if (a.provider !== "codex" || !rc || rc.available_count < 1) return null;
  const expires = rc.credits.map((c) => c.expires_at).filter((t): t is number => !!t);
  const soonest = expires.length ? Math.min(...expires) : null;
  const eligible = needsReset(a.windows);
  const covers = coveredLimits(a);
  const why = eligible ? "Restore limits below 100% back to 100%" : "Usage does not need a reset right now";
  return (
    <div
      data-testid="reset-note"
      className="mt-2.5 flex flex-wrap items-center gap-x-3 gap-y-1.5 rounded-lg bg-accent-tint px-3 py-2"
    >
      <span className="min-w-0 text-[12.5px] text-ink-48">
        <b className="font-semibold text-ink">
          {rc.available_count} reset{rc.available_count === 1 ? "" : "s"} available
        </b>
        {soonest && <> · expires {fmtDate(soonest)}</>}
        {covers.length > 0 && <> · covers {covers.join(", ")}</>}
      </span>
      <span className="ml-auto" title={why}>
        <Button disabled={busy || !eligible} onClick={onUse} aria-label={`Use reset on ${a.label}`}>
          Use reset
        </Button>
      </span>
    </div>
  );
}

// Names what the confirm dialog tells the user a reset will touch.
export const coveredLimits = (a: AccountView) =>
  a.windows.filter((w) => (remaining(w) ?? 100) < 100).map((w) => w.label);

export function AccountRow({
  a,
  busy,
  onSwitch,
  onRemove,
  onUseReset,
}: {
  a: AccountView;
  busy: boolean;
  onSwitch: () => void;
  onRemove: () => void;
  onUseReset: () => void;
}) {
  return (
    <RowShell searchId={`account:${a.provider}:${a.id}`} active={a.active}>
      <div className="flex flex-wrap items-center gap-x-2 gap-y-2">
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <span className={cn("text-[14px] tracking-[-0.011em]", a.active ? "font-bold" : "font-semibold")}>{a.label}</span>
          {a.active && <Badge className="bg-ink text-canvas">Active</Badge>}
          <Plan plan={a.plan} />
          {!a.ok && <Badge variant="err">Error</Badge>}
          <span className="text-xs text-ink-48">{a.id}</span>
        </div>
        <span className="ml-auto flex gap-2">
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
      <ResetNote a={a} busy={busy} onUse={onUseReset} />
      <Windows windows={a.windows} detail={a.detail} />
    </RowShell>
  );
}

// The CLI's current login when no saved account matches it.
export function UnsavedRow({ p, busy, onAdd }: { p: UsageProvider; busy: boolean; onAdd: () => void }) {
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
export function ProviderRow({ p }: { p: UsageProvider }) {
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

export function ConfirmDialog({
  title,
  children,
  confirmLabel,
  busy,
  onConfirm,
  onCancel,
}: {
  title: string;
  children: ReactNode;
  confirmLabel: string;
  busy: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  return (
    <div
      className="fixed inset-0 z-50 grid place-items-center bg-ink/40 p-4"
      onMouseDown={(e) => e.target === e.currentTarget && onCancel()}
      onKeyDown={(e) => e.key === "Escape" && onCancel()}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className="w-[min(420px,100%)] rounded-[18px] border-[0.5px] border-line bg-canvas p-5 shadow-[var(--shadow-pop)]"
      >
        <div className="text-[15px] font-semibold tracking-[-0.011em]">{title}</div>
        <div className="mt-2 text-[13px] text-ink-48">{children}</div>
        <div className="mt-5 flex justify-end gap-2">
          <Button onClick={onCancel} autoFocus>
            Cancel
          </Button>
          <Button variant="danger" disabled={busy} onClick={onConfirm}>
            {confirmLabel}
          </Button>
        </div>
      </div>
    </div>
  );
}

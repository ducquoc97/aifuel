import { useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Monogram } from "@/components/Monogram";
import { RowMenu, type RowMenuItem } from "@/components/RowMenu";
import { WindowRow } from "@/components/WindowRow";
import { usePrivacy } from "@/lib/privacy";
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

// One flat section per provider: a heading, then rows separated by hairlines.
export function Region({
  label,
  icon,
  title,
  action,
  quiet,
  children,
}: {
  label: string;
  icon?: ReactNode;
  title: string;
  action?: ReactNode;
  quiet?: boolean;
  children: ReactNode;
}) {
  return (
    <section aria-label={label}>
      <div
        className={cn(
          "flex min-h-8 items-center gap-2.5 border-b border-line pb-2",
          quiet ? "text-[13px] font-medium text-ink-48" : "text-[15px] font-semibold tracking-[-0.011em]",
        )}
      >
        {icon}
        <span className="whitespace-nowrap">{title}</span>
        {action && <span className="ml-auto shrink-0">{action}</span>}
      </div>
      <div className="divide-y divide-hairline">{children}</div>
    </section>
  );
}

export function EmptyCard({ children }: { children: ReactNode }) {
  return <div className="py-5 text-[13px] text-ink-48">{children}</div>;
}

// Identity left, quota middle, actions right; stacks under 768px.
function RowShell({
  searchId,
  identity,
  actions,
  children,
}: {
  searchId: string;
  identity: ReactNode;
  actions?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div
      data-search-id={searchId}
      className="group grid grid-cols-[minmax(0,1fr)_auto] gap-x-6 gap-y-3 py-4 md:grid-cols-[minmax(0,2fr)_minmax(0,3fr)_7rem]"
    >
      <div className="min-w-0">{identity}</div>
      <div className="flex items-center justify-end gap-1 md:col-start-3 md:row-start-1">{actions}</div>
      <div className="col-span-2 min-w-0 md:col-span-1 md:col-start-2 md:row-start-1">{children}</div>
    </div>
  );
}

function Windows({ windows, detail, urgent }: { windows: AccountWindow[]; detail?: string | null; urgent?: boolean }) {
  return (
    <>
      {detail && <div className="mb-2 text-[12.5px] text-ink-48">{detail}</div>}
      {windows.map((w, i) => (
        <WindowRow key={i} w={w} urgent={urgent} />
      ))}
    </>
  );
}

const cap = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

// The one solid mark on a row: the login in use.
function ActiveMark({ suffix }: { suffix?: string }) {
  return (
    <span className="inline-flex items-center gap-1.5 text-xs text-ink-48">
      <span aria-hidden className="size-1.5 rounded-full bg-ink" />
      Active{suffix}
    </span>
  );
}

// Banked Codex usage-limit resets, as one muted line. A reset restores every
// covered allowance below 100% and is consumed, so "Use reset" only appears
// once one is below 80%; the expiry and that condition live in the tooltip.
function ResetNote({ a, busy, onUseReset }: { a: AccountView; busy: boolean; onUseReset: () => void }) {
  const rc = a.reset_credits;
  if (a.provider !== "codex" || !rc || rc.available_count < 1) return null;
  const expires = rc.credits.map((c) => c.expires_at).filter((t): t is number => !!t);
  const soonest = expires.length ? Math.min(...expires) : null;
  const eligible = needsReset(a.windows);
  const tip = [soonest && `Expires ${fmtDate(soonest)}`, !eligible && "Usable when a limit drops below 80%"]
    .filter(Boolean)
    .join(". ");
  return (
    <div data-testid="reset-note" className="mt-1 text-xs text-ink-48" title={tip || undefined}>
      {rc.available_count} reset{rc.available_count === 1 ? "" : "s"}
      {eligible && (
        <>
          {" · "}
          <button
            type="button"
            disabled={busy}
            onClick={onUseReset}
            className="font-medium text-ink underline underline-offset-2 hover:no-underline disabled:opacity-50"
          >
            Use reset
          </button>
        </>
      )}
    </div>
  );
}

// Names what the confirm dialog tells the user a reset will touch.
export const coveredLimits = (a: AccountView) =>
  a.windows.filter((w) => (remaining(w) ?? 100) < 100).map((w) => w.label);

// Quiet by default: Switch appears on hover or focus (always on touch), the rest lives in the menu.
const REVEAL =
  "opacity-0 transition-opacity group-hover:opacity-100 group-focus-within:opacity-100 pointer-coarse:opacity-100";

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
  const { mask } = usePrivacy();
  const name = mask(a.label);
  const items: RowMenuItem[] = [];
  if (!a.active) items.push({ label: "Switch to this account", onSelect: onSwitch, disabled: busy });
  items.push({ label: "Remove", onSelect: onRemove, disabled: busy });
  return (
    <RowShell
      searchId={`account:${a.provider}:${a.id}`}
      identity={
        <>
          <div className="flex flex-wrap items-center gap-x-2.5 gap-y-0.5">
            <span className={cn("text-[14px] tracking-[-0.011em]", a.active ? "font-semibold" : "font-medium")}>{name}</span>
            {a.active && <ActiveMark />}
          </div>
          <div className="mt-0.5 text-xs text-ink-48">
            {a.id !== a.label && <>{mask(a.id)}</>}
            {a.plan && <>{a.id !== a.label && " · "}{cap(a.plan)}</>}
            {!a.ok && <> · Error</>}
          </div>
          <ResetNote a={a} busy={busy} onUseReset={onUseReset} />
        </>
      }
      actions={
        <>
          {!a.active && (
            <Button variant="ghost" size="sm" className={REVEAL} disabled={busy} onClick={onSwitch} aria-label={`Switch to ${name}`}>
              Switch
            </Button>
          )}
          <RowMenu label={`Actions for ${name}`} items={items} />
        </>
      }
    >
      <Windows windows={a.windows} detail={a.detail} urgent={a.active} />
    </RowShell>
  );
}

// The CLI's current login when no saved account matches it.
export function UnsavedRow({ p, busy, onAdd }: { p: UsageProvider; busy: boolean; onAdd: () => void }) {
  return (
    <RowShell
      searchId={`account:${p.key}:unsaved`}
      identity={
        <>
          <div className="flex flex-wrap items-center gap-x-2.5 gap-y-0.5">
            <span className="text-[14px] font-semibold tracking-[-0.011em]">Current login</span>
            <ActiveMark suffix=" · not saved" />
          </div>
          <div className="mt-0.5 text-xs text-ink-48">
            {p.plan && cap(p.plan)}
            {p.source !== "live" && <>{p.plan && " · "}Error</>}
          </div>
        </>
      }
      actions={<RowMenu label={`Actions for current ${p.name} login`} items={[{ label: "Add", onSelect: onAdd, disabled: busy }]} />}
    >
      <Windows windows={p.windows ?? []} detail={p.detail} urgent />
    </RowShell>
  );
}

// Providers with a single login: quota only, nothing to switch.
export function ProviderRow({ p }: { p: UsageProvider }) {
  const [all, setAll] = useState(false);
  const windows = p.windows ?? [];
  const shown = all ? windows : windows.slice(0, OTHER_PREVIEW);
  return (
    <RowShell
      searchId={`account:${p.key}`}
      identity={
        <>
          <div className="flex items-center gap-2">
            <Monogram name={p.key} size="inline" />
            <span className="text-[14px] font-medium tracking-[-0.011em]">{p.name}</span>
          </div>
          <div className="mt-0.5 text-xs text-ink-48">
            {p.plan && cap(p.plan)}
            {p.source !== "live" && <>{p.plan && " · "}Unavailable</>}
          </div>
        </>
      }
    >
      <Windows windows={shown} detail={p.detail} />
      {windows.length > OTHER_PREVIEW && (
        <button
          className="mt-3 text-xs text-ink-48 underline-offset-2 hover:text-ink hover:underline"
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
          <Button variant="primary" disabled={busy} onClick={onConfirm}>
            {confirmLabel}
          </Button>
        </div>
      </div>
    </div>
  );
}

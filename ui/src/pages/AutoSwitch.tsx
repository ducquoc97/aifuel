import { useState } from "react";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import {
  AUTO_INTERVAL,
  AUTO_THRESHOLD,
  type AccountView,
  type AutoRotate,
} from "@/lib/accounts";
import { ConfirmDialog } from "./AccountParts";

export interface AutoDraft {
  enabled: boolean;
  threshold_remaining: number;
  pool: string[] | null;
  interval_seconds: number;
}

const within = (n: number, r: { min: number; max: number }) => Number.isInteger(n) && n >= r.min && n <= r.max;

function Row({ label, hint, children }: { label: string; hint?: string; children: React.ReactNode }) {
  return (
    <label className="flex h-8 items-center justify-between gap-4 text-[13px] text-ink">
      <span>
        {label}
        {hint && <span className="ml-1.5 text-ink-48">{hint}</span>}
      </span>
      {children}
    </label>
  );
}

// One modal per provider: on/off, the percent left that triggers a switch,
// the shared check interval, and which accounts rotation may switch to.
export function AutoSwitchDialog({
  title,
  accounts,
  auto,
  intervalSeconds,
  busy,
  mask,
  onSave,
  onCancel,
}: {
  title: string;
  accounts: AccountView[];
  auto: AutoRotate;
  intervalSeconds: number;
  busy: boolean;
  mask: (s: string) => string;
  onSave: (draft: AutoDraft) => void;
  onCancel: () => void;
}) {
  const [enabled, setEnabled] = useState(auto.enabled);
  const [threshold, setThreshold] = useState(String(auto.threshold_remaining));
  const [interval, setInterval] = useState(String(intervalSeconds));
  const [pool, setPool] = useState<string[] | null>(auto.pool);

  const ids = accounts.map((a) => a.id);
  const chosen = pool ?? ids;
  const toggle = (id: string) => {
    const next = chosen.includes(id) ? chosen.filter((x) => x !== id) : [...chosen, id];
    setPool(ids.every((x) => next.includes(x)) ? null : next);
  };
  const valid = within(Number(threshold), AUTO_THRESHOLD) && within(Number(interval), AUTO_INTERVAL);

  return (
    <ConfirmDialog
      title={`${title} auto-switch`}
      confirmLabel="Save"
      busy={busy || !valid}
      onCancel={onCancel}
      onConfirm={() =>
        onSave({ enabled, threshold_remaining: Number(threshold), interval_seconds: Number(interval), pool })
      }
    >
      <div className="flex flex-col gap-1">
        <Row label="Auto-switch">
          <Switch checked={enabled} onCheckedChange={setEnabled} aria-label="Auto-switch" />
        </Row>
        <Row label="Switch at" hint="% left">
          <Input
            type="number"
            inputMode="numeric"
            className="w-20 text-right tabular-nums"
            min={AUTO_THRESHOLD.min}
            max={AUTO_THRESHOLD.max}
            value={threshold}
            aria-invalid={!within(Number(threshold), AUTO_THRESHOLD)}
            onChange={(e) => setThreshold(e.target.value)}
          />
        </Row>
        <Row label="Check every" hint="seconds">
          <Input
            type="number"
            inputMode="numeric"
            className="w-20 text-right tabular-nums"
            min={AUTO_INTERVAL.min}
            max={AUTO_INTERVAL.max}
            value={interval}
            aria-invalid={!within(Number(interval), AUTO_INTERVAL)}
            onChange={(e) => setInterval(e.target.value)}
          />
        </Row>
        <div className="mt-2 border-t border-hairline pt-3" role="group" aria-label="Accounts to switch between">
          <div className="mb-1 text-xs text-ink-48">Switch between</div>
          <label className="flex h-8 items-center gap-2.5 text-[13px] text-ink">
            <input
              type="checkbox"
              checked={pool === null}
              onChange={() => setPool(pool === null ? [] : null)}
              className="size-3.5 accent-[var(--color-ink)]"
            />
            All accounts
          </label>
          {accounts.map((a) => (
            <label key={a.id} className="flex h-8 items-center gap-2.5 text-[13px] text-ink">
              <input
                type="checkbox"
                checked={chosen.includes(a.id)}
                onChange={() => toggle(a.id)}
                className="size-3.5 accent-[var(--color-ink)]"
              />
              <span className="min-w-0 truncate">{mask(a.label)}</span>
            </label>
          ))}
        </div>
      </div>
    </ConfirmDialog>
  );
}

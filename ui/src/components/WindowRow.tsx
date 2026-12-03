import { useEffect, useState } from "react";
import { fmtCountdown, fmtDate } from "@/lib/format";
import type { AccountWindow } from "@/lib/accounts";
import { cn } from "@/lib/utils";

const PERIOD_LABEL: Record<string, string> = {
  "5h": "5-hour", daily: "daily", weekly: "weekly", monthly: "monthly", unknown: "window",
};
const PERIOD_ORDER = ["monthly", "weekly", "daily", "5h", "unknown"];

// The longest window is the account's headline one.
export function anchorPeriod(windows: AccountWindow[]) {
  return windows
    .slice()
    .sort((a, b) => PERIOD_ORDER.indexOf(a.period) - PERIOD_ORDER.indexOf(b.period))[0]
    ?.period;
}

function barColor(rem: number | null) {
  if (rem === null) return "var(--ink-qua)";
  if (rem <= 10) return "var(--err)";
  if (rem <= 30) return "var(--warn)";
  return "var(--ok)";
}

// One quota window: percent left, a bar, and the reset as a live
// relative time with the absolute time in the tooltip.
export function WindowRow({ w, isAnchor }: { w: AccountWindow; isAnchor: boolean }) {
  const rem = w.remaining_percent ?? null;
  const width = rem === null ? 100 : Math.max(2, Math.min(100, rem));
  const col = barColor(rem);
  const norm = (t: string) => t.toLowerCase().replace(/[^a-z0-9]/g, "");
  const showPeriod = w.period !== "unknown" && norm(w.label) !== norm(PERIOD_LABEL[w.period] || w.period);
  const text = () => (w.resets_at ? "resets in " + fmtCountdown(w.resets_at - Date.now() / 1000) : "no reset time");
  const [countdown, setCountdown] = useState(text);
  useEffect(() => {
    const update = () => setCountdown(text());
    update();
    const t = setInterval(update, 1000);
    return () => clearInterval(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [w.resets_at]);

  return (
    <div className="mt-3.5 first:mt-0">
      <div className="flex items-baseline justify-between gap-2">
        <span className="flex min-w-0 items-center gap-1.5 text-[13px] font-medium tracking-[-0.006em] text-ink">
          <span className="truncate">{w.label}</span>
          {showPeriod && (
            <span
              className={cn(
                "flex-none rounded-full bg-ink/[0.04] px-[7px] py-0.5 text-[11px] font-medium tracking-[0.004em] text-ink-48",
                isAnchor && "bg-accent-tint text-accent",
              )}
            >
              {PERIOD_LABEL[w.period] || w.period}
            </span>
          )}
        </span>
        <span className="flex-none text-[13px] font-semibold tabular-nums" style={{ color: col }}>
          {rem === null ? "n/a" : `${rem.toFixed(0)}% left`}
        </span>
      </div>
      <div
        className="mt-2 h-1.5 overflow-hidden rounded-full bg-ink/[0.06]"
        role="progressbar"
        aria-valuenow={rem ?? 0}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-label={`${w.label} remaining`}
      >
        <div
          className="h-full rounded-full transition-[width] duration-500"
          style={{ width: `${width}%`, background: col, opacity: rem === null ? 0.35 : 1 }}
        />
      </div>
      <div
        className="mt-[7px] text-[11.5px] tabular-nums text-ink-48"
        title={w.resets_at ? fmtDate(w.resets_at) : undefined}
      >
        {countdown}
      </div>
    </div>
  );
}

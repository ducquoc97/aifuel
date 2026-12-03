import { useEffect, useState } from "react";
import { fmtCountdown, fmtDate } from "@/lib/format";
import type { AccountWindow } from "@/lib/accounts";
import { cn } from "@/lib/utils";

const PERIOD_LABEL: Record<string, string> = {
  "5h": "5-hour", daily: "daily", weekly: "weekly", monthly: "monthly", unknown: "window",
};

// The one urgent signal on the page: a window that is out or nearly out.
const URGENT_BELOW = 10;

// One quota window: name, percent left, a thin neutral bar and the reset as a
// live relative time with the absolute time in the tooltip. The percent turns
// red when the window is out, or nearly out on the account in use (`urgent`).
export function WindowRow({ w, urgent = false }: { w: AccountWindow; urgent?: boolean }) {
  const rem = w.remaining_percent ?? null;
  const width = rem === null ? 0 : Math.max(0, Math.min(100, rem));
  const low = rem !== null && (rem <= 0 || (urgent && rem <= URGENT_BELOW));
  const norm = (t: string) => t.toLowerCase().replace(/[^a-z0-9]/g, "");
  const period = w.period !== "unknown" && norm(w.label) !== norm(PERIOD_LABEL[w.period] || w.period) ? PERIOD_LABEL[w.period] || w.period : null;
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
    <div className="mt-3 first:mt-0">
      <div className="flex items-baseline justify-between gap-3 text-[13px]">
        <span className="min-w-0 text-ink-80">
          {w.label}
          {period && <span className="text-ink-48"> · {period}</span>}
          <span className="tabular-nums text-ink-48" title={w.resets_at ? fmtDate(w.resets_at) : undefined}>
            {" · "}
            {countdown}
          </span>
        </span>
        <span className={cn("flex-none tabular-nums", low ? "font-semibold text-err" : "text-ink")}>
          {rem === null ? "n/a" : `${rem.toFixed(0)}% left`}
        </span>
      </div>
      <div
        className="mt-1.5 h-[3px] overflow-hidden rounded-full bg-ink/[0.08]"
        role="progressbar"
        aria-valuenow={rem ?? 0}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-label={`${w.label} remaining`}
      >
        <div className={cn("h-full rounded-full transition-[width] duration-500", low ? "bg-err" : "bg-ink/30")} style={{ width: `${width}%` }} />
      </div>
    </div>
  );
}

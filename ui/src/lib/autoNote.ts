import type { AutoRotate } from "./accounts.ts";
import { fmtCountdown } from "./format.ts";

const clock = (at: number) => {
  const d = new Date(at * 1000);
  const time = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  return d.toDateString() === new Date().toDateString() ? time : `${d.toLocaleDateString([], { month: "short", day: "numeric" })} ${time}`;
};

// fmtCountdown without seconds: the note is not a ticking clock.
const shortCountdown = (sec: number) => fmtCountdown(Math.ceil(sec / 60) * 60).replace(/ 0s$/, "").replace(/ \d+s$/, "");

// The one muted line under a section header. It is always present, so
// turning auto-switch on never moves the rows below it.
export function autoNote(
  auto: AutoRotate,
  accountCount: number,
  mask: (s: string) => string,
  needsRestart: boolean,
): string {
  if (!auto.enabled) return "Auto-switch off";
  const n = auto.pool?.length ?? accountCount;
  const base = `Auto-switch at ${auto.threshold_remaining}% · ${n} ${n === 1 ? "account" : "accounts"}`;
  const e = auto.last;
  if (!e) return base;
  if (e.exhausted) {
    const wait = e.next_reset ? e.next_reset - Date.now() / 1000 : 0;
    return `${base} · All accounts out of quota${wait > 0 ? ` · next reset in ${shortCountdown(wait)}` : ""}`;
  }
  const moved = `Switched from ${mask(e.from ?? "?")} to ${mask(e.to ?? "?")} at ${clock(e.at)}`;
  return `${base} · ${moved}${needsRestart ? " · Restart to use it" : ""}`;
}

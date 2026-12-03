import { cn } from "@/lib/utils";

export interface SegmentOption<T extends string> {
  id: T;
  label: string;
  count?: number;
}

// One segmented control for every page: a flat grey track, the chosen
// option raised on white. Every segment shares one height so groups line up.
export function Segmented<T extends string>({
  options,
  value,
  onChange,
  role,
  label,
  segmentClass,
}: {
  options: readonly SegmentOption<T>[];
  value: T;
  onChange: (id: T) => void;
  role: "tab" | "radio" | "toggle";
  label: string;
  segmentClass?: string;
}) {
  const group = role === "tab" ? "tablist" : role === "radio" ? "radiogroup" : "group";
  return (
    <div role={group} aria-label={label} className="inline-flex h-8 w-fit gap-0.5 rounded-lg bg-fill-3 p-0.5">
      {options.map((o) => {
        const on = o.id === value;
        const state =
          role === "tab" ? { role: "tab", "aria-selected": on } : role === "radio" ? { role: "radio", "aria-checked": on } : { "aria-pressed": on };
        return (
          <button
            key={o.id}
            type="button"
            {...state}
            onClick={() => !on && onChange(o.id)}
            className={cn(
              "inline-flex h-7 cursor-pointer items-center justify-center gap-1.5 rounded-md px-3 text-[12.5px] font-medium tracking-[-0.004em] transition-colors",
              on ? "bg-canvas text-ink shadow-[var(--shadow-card)]" : "text-ink-48 hover:text-ink",
              segmentClass,
            )}
          >
            {o.label}
            {o.count !== undefined && <span className="tabular-nums text-ink-48">{o.count}</span>}
          </button>
        );
      })}
    </div>
  );
}

import { useEffect, useId, useRef, useState } from "react";
import { MoreHorizontal } from "lucide-react";

export interface RowMenuItem {
  label: string;
  onSelect: () => void;
  disabled?: boolean;
  // Shown under a disabled item so the reason is never hidden in a tooltip.
  reason?: string;
}

// Overflow menu: ⋯ button, ↑/↓ to move, Enter to pick, Esc or outside click closes.
export function RowMenu({ label, items }: { label: string; items: RowMenuItem[] }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLSpanElement>(null);
  const btn = useRef<HTMLButtonElement>(null);
  const id = useId();

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [open]);

  useEffect(() => {
    if (open) ref.current?.querySelector<HTMLElement>('[role="menuitem"]:not([aria-disabled="true"])')?.focus();
  }, [open]);

  const close = (refocus: boolean) => {
    setOpen(false);
    if (refocus) btn.current?.focus();
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      close(true);
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const els = Array.from(ref.current?.querySelectorAll<HTMLElement>('[role="menuitem"]:not([aria-disabled="true"])') ?? []);
      if (!els.length) return;
      const i = els.indexOf(document.activeElement as HTMLElement);
      els[(i + (e.key === "ArrowDown" ? 1 : -1) + els.length) % els.length].focus();
    } else if (e.key === "Tab") setOpen(false);
  };

  return (
    <span ref={ref} className="relative inline-flex" onKeyDown={onKeyDown}>
      <button
        ref={btn}
        type="button"
        aria-label={label}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        onClick={() => setOpen((o) => !o)}
        className="inline-flex size-8 items-center justify-center rounded-lg text-ink-48 transition-colors hover:bg-ink/[0.06] hover:text-ink"
      >
        <MoreHorizontal className="size-4" />
      </button>
      {open && (
        <div
          id={id}
          role="menu"
          aria-label={label}
          className="absolute right-0 top-full z-40 mt-1 w-56 rounded-[11px] border-[0.5px] border-line bg-canvas p-1 shadow-[var(--shadow-pop)]"
        >
          {items.map((it) => (
            <button
              key={it.label}
              type="button"
              role="menuitem"
              aria-disabled={it.disabled || undefined}
              tabIndex={-1}
              onClick={() => {
                if (it.disabled) return;
                close(false);
                it.onSelect();
              }}
              className="block w-full rounded-lg px-2.5 py-1.5 text-left text-[13px] text-ink hover:bg-ink/[0.06] focus:bg-ink/[0.06] focus:outline-none aria-disabled:cursor-default aria-disabled:text-ink-48 aria-disabled:hover:bg-transparent"
            >
              {it.label}
              {it.disabled && it.reason && <span className="block text-[11.5px] font-normal text-ink-48">{it.reason}</span>}
            </button>
          ))}
        </div>
      )}
    </span>
  );
}

import { Monogram } from "@/components/Monogram";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { Search, X } from "lucide-react";
import { loadSearchItems, reveal, searchItems, type SearchItem } from "@/lib/search";
import { usePrivacy } from "@/lib/privacy";
import { cn } from "@/lib/utils";

const isMac = typeof navigator !== "undefined" && /mac/i.test(navigator.platform);

// Header search: pages plus everything the dashboard already loads.
// "/" or Ctrl/Cmd+K focuses it, arrows move, Enter opens, Esc closes.
export function GlobalSearch({ pages }: { pages: SearchItem[] }) {
  const navigate = useNavigate();
  const { mask } = usePrivacy();
  const inputRef = useRef<HTMLInputElement>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const listId = useId();
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  const [mobile, setMobile] = useState(false);
  const [active, setActive] = useState(0);
  const [loaded, setLoaded] = useState<SearchItem[]>([]);

  const results = useMemo(() => searchItems([...pages, ...loaded], query), [pages, loaded, query]);

  const close = () => {
    setOpen(false);
    setMobile(false);
    setQuery("");
    inputRef.current?.blur();
  };

  const openSearch = () => {
    setOpen(true);
    setMobile(true);
    setActive(0);
    loadSearchItems().then(setLoaded);
    requestAnimationFrame(() => inputRef.current?.focus());
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const el = document.activeElement as HTMLElement | null;
      const typing = !!el && (/^(input|textarea|select)$/i.test(el.tagName) || el.isContentEditable);
      const combo = (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k";
      if (combo || (e.key === "/" && !typing && !e.ctrlKey && !e.metaKey && !e.altKey)) {
        e.preventDefault();
        openSearch();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) close();
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [open]);

  useEffect(() => setActive(0), [query]);

  // Warm the index so the first query already has data.
  useEffect(() => {
    loadSearchItems().then(setLoaded);
  }, []);

  const choose = (item: SearchItem) => {
    close();
    navigate(item.to);
    if (item.target) reveal(item.target);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!results.length) return;
      setActive((a) => (a + (e.key === "ArrowDown" ? 1 : -1) + results.length) % results.length);
    } else if (e.key === "Enter" && results[active]) {
      e.preventDefault();
      choose(results[active]);
    }
  };

  useEffect(() => {
    document.getElementById(`${listId}-${active}`)?.scrollIntoView({ block: "nearest" });
  }, [active, listId]);

  let lastKind = "";
  return (
    <div ref={rootRef} className="contents">
      <button
        type="button"
        aria-label="Search"
        onClick={openSearch}
        className="inline-flex size-10 items-center justify-center rounded-lg text-ink-48 hover:bg-ink/[0.06] hover:text-ink md:hidden"
      >
        <Search className="size-[18px]" />
      </button>
      <div
        className={cn(
          "relative md:block md:w-[260px] lg:w-[300px]",
          mobile
            ? "max-md:absolute max-md:inset-0 max-md:z-10 max-md:flex max-md:items-center max-md:bg-canvas max-md:px-4"
            : "max-md:hidden",
        )}
      >
        <div className="flex w-full items-center gap-1.5 rounded-lg border-[0.5px] border-line bg-ink/[0.04] px-2.5 py-1.5 focus-within:border-accent focus-within:ring-1 focus-within:ring-accent">
          <Search className="size-3.5 flex-none text-ink-48" />
          <input
            ref={inputRef}
            role="combobox"
            aria-label="Search"
            aria-expanded={open}
            aria-controls={listId}
            aria-activedescendant={open && results[active] ? `${listId}-${active}` : undefined}
            aria-autocomplete="list"
            autoComplete="off"
            spellCheck={false}
            placeholder="Search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onFocus={() => (open ? undefined : openSearch())}
            onKeyDown={onKeyDown}
            className="w-full min-w-0 appearance-none border-none bg-transparent text-[13px] text-ink outline-none placeholder:text-ink-48"
          />
          <kbd className="flex-none rounded border-[0.5px] border-line px-1.5 text-[11px] leading-5 text-ink-48 max-md:hidden">
            {isMac ? "⌘K" : "Ctrl K"}
          </kbd>
          <button
            type="button"
            aria-label="Close search"
            onClick={close}
            className="inline-flex size-6 flex-none items-center justify-center rounded-md text-ink-48 hover:text-ink md:hidden"
          >
            <X className="size-4" />
          </button>
        </div>
        {open && (
          <ul
            id={listId}
            role="listbox"
            aria-label="Search results"
            className="absolute right-0 top-full z-50 mt-1.5 max-h-[min(420px,70vh)] w-[360px] overflow-y-auto rounded-[11px] border-[0.5px] border-line bg-canvas p-1.5 shadow-[var(--shadow-pop)] max-md:fixed max-md:inset-x-3 max-md:top-[64px] max-md:w-auto"
          >
            {results.length === 0 && (
              <li role="presentation" className="px-3 py-4 text-center text-[12.5px] text-ink-48">
                No results
              </li>
            )}
            {results.map((r, i) => {
              const header = r.kind !== lastKind;
              lastKind = r.kind;
              return (
                <li key={r.id} role="presentation">
                  {header && (
                    <div className="px-2.5 pb-1 pt-2 text-[10.5px] font-bold uppercase tracking-[0.07em] text-ink-48">
                      {r.kind}
                    </div>
                  )}
                  <div
                    id={`${listId}-${i}`}
                    role="option"
                    aria-selected={i === active}
                    onMouseDown={(e) => e.preventDefault()}
                    onClick={() => choose(r)}
                    onMouseMove={() => i !== active && setActive(i)}
                    className={cn(
                      "flex min-h-9 cursor-pointer items-center justify-between gap-3 rounded-lg px-2.5 py-1.5 text-[13px]",
                      i === active ? "bg-accent-tint text-ink" : "text-ink-80",
                    )}
                  >
                    <span className="flex min-w-0 items-center gap-2">
                      {r.icon && <Monogram name={r.icon} size="inline" />}
                      <span className="min-w-0 truncate font-medium">{r.kind === "Accounts" ? mask(r.label) : r.label}</span>
                    </span>
                    {r.hint && <span className="min-w-0 flex-none max-w-[45%] truncate text-xs text-ink-48">{r.hint}</span>}
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </div>
  );
}

import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { RefreshCw } from "lucide-react";
import { useHeaderActions } from "@/components/AppShell";
import { Button } from "@/components/ui/button";
import { toast } from "sonner";

// Shared topbar contract for every page: a Refresh button pinned through
// the shell's header-actions context.
export function usePageHeader(onRefresh: () => Promise<unknown> | void, extra?: ReactNode) {
  const { setActions } = useHeaderActions();
  const [busy, setBusy] = useState(false);

  // Callers pass inline functions; a ref keeps `refresh` stable so the
  // header-actions effect does not re-run on every render.
  const latest = useRef(onRefresh);
  latest.current = onRefresh;

  const refresh = useCallback(async () => {
    setBusy(true);
    try {
      await latest.current();
    } finally {
      setBusy(false);
    }
  }, []);

  // Layout effect: the actions must be in the header before first paint,
  // otherwise the search box visibly jumps when they mount.
  useLayoutEffect(() => {
    setActions(
      <>
        {extra}
        <Button onClick={refresh} aria-label="Refresh this page" disabled={busy}>
          <RefreshCw className={busy ? "animate-spin" : undefined} />
          Refresh
        </Button>
      </>,
    );
    return () => setActions(null);
  }, [setActions, busy, refresh, extra]);
}

// navigator.clipboard with a textarea fallback; the button label flips
// so the user sees the copy actually landed.
export function CopyButton({ text, label = "Copy", className }: { text: string; label?: string; className?: string }) {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    const done = () => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1600);
    };
    try {
      await navigator.clipboard.writeText(text);
      done();
    } catch {
      const ta = document.createElement("textarea");
      ta.value = text;
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      try {
        document.execCommand("copy");
        done();
      } catch {
        toast.error("Copy failed - select the text manually.");
      }
      ta.remove();
    }
  };
  return (
    <Button type="button" className={className} onClick={copy}>
      {copied ? "Copied" : label}
    </Button>
  );
}

export function Msg({ children }: { children: ReactNode }) {
  if (!children) return null;
  return (
    <div role="status" aria-live="polite" className="mt-3 text-[12.5px] text-ink-48">
      {children}
    </div>
  );
}

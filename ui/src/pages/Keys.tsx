import { useSearchParams } from "react-router-dom";
import Credentials from "@/pages/Credentials";
import GatewayKeys from "@/pages/gateway/Keys";
import { cn } from "@/lib/utils";

// Two kinds of keys on one page: what aifuel uses upstream (provider
// credentials) and what clients use to call the gateway (gateway keys).
const TABS = [
  { id: "provider", label: "Provider credentials" },
  { id: "gateway", label: "Gateway keys" },
] as const;

export default function Keys() {
  const [params, setParams] = useSearchParams();
  const tab = params.get("tab") === "gateway" ? "gateway" : "provider";
  return (
    <div className="flex flex-col gap-4">
      <div role="tablist" aria-label="Key kinds" className="inline-flex w-fit gap-0.5 rounded-full bg-ink/[0.04] p-[3px]">
        {TABS.map((t) => (
          <button
            key={t.id}
            role="tab"
            type="button"
            aria-selected={tab === t.id}
            onClick={() => setParams({ tab: t.id }, { replace: true })}
            className={cn(
              "rounded-full px-3.5 py-1 text-[12.5px] font-medium tracking-[-0.004em] transition-colors",
              tab === t.id ? "bg-canvas font-semibold text-ink shadow-[var(--shadow-hover)]" : "text-ink-48",
            )}
          >
            {t.label}
          </button>
        ))}
      </div>
      {tab === "gateway" ? <GatewayKeys /> : <Credentials />}
    </div>
  );
}

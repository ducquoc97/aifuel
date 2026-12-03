import { useCallback, useEffect, useState, type FormEvent } from "react";
import { toast } from "sonner";
import { ChevronDown, Plus } from "lucide-react";
import { apiGet, apiPut } from "@/lib/api";
import { useModels } from "@/lib/models";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Monogram } from "@/components/Monogram";
import { RowMenu } from "@/components/RowMenu";
import { SelectorPicker, assembleSelector, type PickerValue } from "@/components/SelectorPicker";
import RouteBoard, { type RouteTable } from "./RouteBoard";
import { Msg, usePageHeader } from "./shared";
import { cn } from "@/lib/utils";

// Routes: aliases + combos from gateway.json. "Dynamic" lists failover
// combos, "Aliases" lists rewrites. Every edit commits through the
// whole-table PUT and offers Undo, which PUTs the previous table back.

type Tab = "combos" | "aliases";
type Full = RouteTable & Record<string, unknown>;

const EMPTY_PICKER: PickerValue = { agent: "", model: "", effort: "", raw: false, rawText: "" };

export default function Routes() {
  const [table, setTable] = useState<RouteTable>({ aliases: {}, combos: {} });
  const [tab, setTab] = useState<Tab>("combos");
  const [expanded, setExpanded] = useState<string | null>(null);
  const [createOpen, setCreateOpen] = useState(false);
  const [createName, setCreateName] = useState("");
  const [picker, setPicker] = useState<PickerValue>(EMPTY_PICKER);
  const [createSteps, setCreateSteps] = useState<string[]>([]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  const { refresh: refreshModels } = useModels();
  const combo = tab === "combos";

  const load = useCallback(async () => {
    try {
      const data = await apiGet<Partial<RouteTable>>("/api/gateway/routes");
      const t = { aliases: data.aliases || {}, combos: data.combos || {} };
      setTable(t);
      setExpanded((cur) => (cur && (cur in t.combos || cur in t.aliases) ? cur : null));
      setError("");
    } catch (e) {
      setTable({ aliases: {}, combos: {} });
      setError(`Could not load routes: ${(e as Error).message}`);
    }
  }, []);

  const refreshAll = useCallback(async () => {
    await Promise.allSettled([load(), refreshModels(true)]);
  }, [load, refreshModels]);
  usePageHeader(refreshAll);
  useEffect(() => {
    load();
    refreshModels();
  }, [load, refreshModels]);

  // The API replaces the whole table: fetch it, apply the change, PUT the
  // merged object (unknown top-level keys such as `models` pass through).
  // The pre-change table is kept so the toast can restore it.
  const commit = useCallback(
    async (fn: (t: RouteTable) => void, message: string) => {
      try {
        const before = await apiGet<Full>("/api/gateway/routes");
        const t: Full = JSON.parse(JSON.stringify({ ...before, aliases: before.aliases || {}, combos: before.combos || {} }));
        fn(t);
        await apiPut("/api/gateway/routes", t);
        toast.success(message, {
          action: {
            label: "Undo",
            onClick: async () => {
              try {
                await apiPut("/api/gateway/routes", before);
                toast.success("Undone.");
              } catch (e) {
                toast.error(`Undo failed: ${(e as Error).message}`);
              }
              load();
            },
          },
        });
      } catch (e) {
        toast.error(`Save failed: ${(e as Error).message}`);
      }
      await load();
    },
    [load],
  );

  const openCreate = (show: boolean) => {
    setCreateOpen(show);
    setExpanded(null);
    setCreateName("");
    setPicker(EMPTY_PICKER);
    setCreateSteps([]);
    setError("");
  };

  const switchTab = (t: Tab) => {
    setTab(t);
    setExpanded(null);
    openCreate(false);
  };

  const addCreateStep = () => {
    const s = assembleSelector(picker);
    if (!s) return;
    setCreateSteps((cur) => [...cur, s]);
    setPicker(EMPTY_PICKER);
  };

  const create = async (e: FormEvent) => {
    e.preventDefault();
    const name = createName.trim();
    const pending = assembleSelector(picker);
    const selectors = combo ? [...createSteps, ...(pending ? [pending] : [])] : pending ? [pending] : [];
    if (!name || !selectors.length) {
      setError(combo ? "Add a name and at least one step." : "Add a name and a target.");
      return;
    }
    setBusy(true);
    await commit((t) => {
      if (combo) t.combos[name] = selectors;
      else t.aliases[name] = selectors[0];
    }, `Added ${name}.`);
    setBusy(false);
    openCreate(false);
    setExpanded(name);
  };

  const names = Object.keys(combo ? table.combos : table.aliases);
  const label = combo ? "combo" : "alias";

  return (
    <section aria-label="Routes">
      <div className="flex flex-wrap items-center justify-between gap-2.5">
        <div role="tablist" aria-label="Route kinds" className="inline-flex gap-0.5 rounded-full bg-ink/[0.04] p-[3px]">
          {(["combos", "aliases"] as const).map((t) => (
            <button
              key={t}
              role="tab"
              type="button"
              aria-selected={tab === t}
              onClick={() => switchTab(t)}
              className={cn(
                "min-h-8 rounded-full px-3.5 text-[12.5px] font-medium tracking-[-0.004em] transition-colors",
                tab === t ? "bg-canvas font-semibold text-ink shadow-[var(--shadow-hover)]" : "text-ink-48",
              )}
            >
              {t === "combos" ? `Dynamic · ${Object.keys(table.combos).length}` : `Aliases · ${Object.keys(table.aliases).length}`}
            </button>
          ))}
        </div>
        <Button variant={createOpen ? "ghost" : "default"} onClick={() => openCreate(!createOpen)}>
          <Plus className="size-3.5" />
          {combo ? "Add combo" : "Add alias"}
        </Button>
      </div>
      <p className="mt-2.5 text-xs text-ink-48">
        {combo
          ? "Requests for a combo's name try its steps top to bottom until one answers."
          : "Requests for an alias's name are sent to its target instead."}
      </p>

      {createOpen && (
        <form className="mt-3 flex flex-col items-start gap-3 border-b border-line pb-4" onSubmit={create}>
          <Input
            name="name"
            maxLength={80}
            required
            autoFocus
            placeholder={combo ? "Name, e.g. heavy" : "Name, e.g. cheap"}
            aria-label="Route name"
            className="w-[240px] max-w-full"
            value={createName}
            onChange={(e) => setCreateName(e.target.value)}
          />
          {combo && createSteps.length > 0 && (
            <ol className="w-full divide-y divide-hairline">
              {createSteps.map((s, i) => (
                <li key={`${i}-${s}`} className="flex min-h-9 items-center gap-2.5 text-[12.5px]">
                  <span className="w-4 text-xs tabular-nums text-ink-48">{i + 1}</span>
                  <span className="font-mono">{s}</span>
                  <Button type="button" variant="ghost" size="sm" className="ml-auto" onClick={() => setCreateSteps((c) => c.filter((_, j) => j !== i))}>
                    Remove
                  </Button>
                </li>
              ))}
            </ol>
          )}
          <div className="flex flex-wrap items-center gap-2">
            <SelectorPicker value={picker} onChange={setPicker} rawPlaceholder="selector" />
            {combo && (
              <Button type="button" onClick={addCreateStep} disabled={!assembleSelector(picker)}>
                <Plus /> Add step
              </Button>
            )}
          </div>
          <div className="flex gap-2 self-end">
            <Button type="button" variant="ghost" onClick={() => openCreate(false)}>
              Cancel
            </Button>
            <Button type="submit" variant="primary" disabled={busy}>
              Create
            </Button>
          </div>
        </form>
      )}

      <div className="mt-2 divide-y divide-hairline">
        {names.length === 0 ? (
          <div className="py-5 text-[13px] text-ink-48">{combo ? "No dynamic routes yet." : "No aliases yet."}</div>
        ) : (
          names.map((name) => {
            const shadowed = combo && Object.prototype.hasOwnProperty.call(table.aliases, name);
            const steps = combo ? table.combos[name] : [table.aliases[name]];
            const isOpen = expanded === name;
            return (
              <div key={name} data-search-id={`route:${label}:${name}`}>
                <div className="flex min-h-11 items-center gap-1">
                  <button
                    type="button"
                    aria-expanded={isOpen}
                    className="flex min-h-11 min-w-0 flex-1 items-center gap-2.5 text-left"
                    onClick={() => setExpanded(isOpen ? null : name)}
                  >
                    <ChevronDown className={cn("size-4 flex-none text-ink-ter transition-transform", !isOpen && "-rotate-90")} />
                    <span className="font-mono text-[13px] font-semibold text-ink">{name}</span>
                    {shadowed && (
                      <span className="text-xs text-ink-48" title="An alias of the same name wins at resolve time">
                        shadowed
                      </span>
                    )}
                    <Monogram name={steps[0]} size="inline" />
                    <span className="min-w-0 truncate font-mono text-xs text-ink-48">
                      {combo ? `${steps.length} ${steps.length === 1 ? "step" : "steps"} · ${steps[0]}` : `→ ${steps[0]}`}
                    </span>
                  </button>
                  <RowMenu
                    label={`Actions for ${name}`}
                    items={[
                      {
                        label: isOpen ? "Collapse" : combo ? "Show steps" : "Show target",
                        onSelect: () => setExpanded(isOpen ? null : name),
                      },
                      {
                        label: `Delete ${label}`,
                        onSelect: () =>
                          commit((t) => {
                            delete t[combo ? "combos" : "aliases"][name];
                          }, `Deleted ${label} ${name}.`),
                      },
                    ]}
                  />
                </div>
                {isOpen && <RouteBoard kind={label} name={name} table={table} commit={commit} />}
              </div>
            );
          })
        )}
      </div>
      <Msg>{error && <span className="text-err">{error}</span>}</Msg>
    </section>
  );
}

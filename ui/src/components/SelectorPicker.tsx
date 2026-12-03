import { Monogram } from "@/components/Monogram";
import { useMemo, useEffect } from "react";
import { Select } from "@/components/ui/select";
import { Input } from "@/components/ui/input";
import { SelectorCombobox, type PickPatch } from "@/components/SelectorCombobox";
import { useModels, type ModelEntry } from "@/lib/models";
import { cn } from "@/lib/utils";

// Selector picker: one searchable integration/model picker (Latest models
// on top, free-text model ids where an integration has no catalog) plus a
// reasoning effort select. "custom selector..." keeps raw selectors
// (route names, planner chains, unpinned efforts) enterable where the
// picker cannot express them. The popover footer refreshes model discovery.

export const PICKER_RAW = "__raw";

const AUTO_NOTES: Record<string, string> = {
  auto: "The gateway picks a provider per request. Logs show what ran.",
  decide: "Like auto, but a decision model picks the lead.",
};

export interface PickerValue {
  agent: string;
  model: string;
  effort: string;
  raw: boolean;
  rawText: string;
}

export function parseSelector(sel: string, integrations: string[]): PickerValue {
  sel = (sel || "").trim();
  if (!sel) return { agent: "", model: "", effort: "", raw: false, rawText: "" };
  const at = sel.lastIndexOf("@");
  const effort = at > 0 && at < sel.length - 1 ? sel.slice(at + 1) : "";
  const base = at > 0 ? sel.slice(0, at) : sel;
  const slash = base.indexOf("/");
  const head = slash === -1 ? base : base.slice(0, slash);
  const rest = slash === -1 ? "" : base.slice(slash + 1);
  if (integrations.includes(head)) {
    return { agent: head, model: rest, effort, raw: false, rawText: "" };
  }
  return { agent: PICKER_RAW, model: "", effort: "", raw: true, rawText: sel };
}

// `agent/model@effort`, dropping empty parts.
export function assembleSelector(v: PickerValue): string {
  if (v.raw) return v.rawText.trim();
  if (!v.agent) return "";
  const m = v.model.trim();
  return v.agent + (m ? "/" + m : "") + (v.effort ? "@" + v.effort : "");
}

export function SelectorPicker({
  value,
  onChange,
  onInteract,
  stack,
  rawPlaceholder,
  disabled,
}: {
  value: PickerValue;
  onChange: (v: PickerValue) => void;
  onInteract?: () => void;
  stack?: boolean;
  rawPlaceholder?: string;
  disabled?: boolean;
}) {
  const { entries, ids, refresh } = useModels();
  useEffect(() => {
    refresh();
  }, [refresh]);

  const integrations = useMemo(() => ids.filter((id) => !id.includes("/")), [ids]);
  const entryMap = useMemo(() => {
    const m = new Map<string, ModelEntry>();
    for (const e of entries) if (e.id) m.set(e.id, e);
    return m;
  }, [entries]);

  const modelEntry =
    value.model && value.agent !== PICKER_RAW
      ? entryMap.get(value.agent + "/" + value.model)
      : undefined;
  const efforts = Array.isArray(modelEntry?.reasoning) ? modelEntry.reasoning! : [];
  const effortDisabled = !efforts.length || disabled;
  const agentNote = AUTO_NOTES[value.agent];

  const set = (patch: Partial<PickerValue>) => {
    onInteract?.();
    onChange({ ...value, ...patch });
  };

  const pick = (p: PickPatch) => {
    if (p.raw) set({ agent: PICKER_RAW, raw: true, model: "", effort: "", rawText: p.rawText || "" });
    else set({ agent: p.agent, raw: false, rawText: "", model: p.model, effort: "" });
  };

  return (
    <div className={cn("flex items-center gap-1.5 flex-wrap min-w-0", stack && "flex-col items-stretch gap-1.5")}>
      <SelectorCombobox
        agent={value.agent === PICKER_RAW ? "" : value.agent}
        model={value.model}
        raw={value.raw}
        integrations={integrations}
        stack={stack}
        disabled={disabled}
        onPick={pick}
        onInteract={onInteract}
      />

      {value.raw ? (
        <Input
          className={cn("font-mono text-xs flex-1 min-w-[240px]", stack && "min-w-0 w-full text-[11.5px]")}
          placeholder={rawPlaceholder || "selector - e.g. auto, cheap, codex/gpt-5@high"}
          aria-label="Raw selector"
          autoComplete="off"
          disabled={disabled}
          value={value.rawText}
          onChange={(e) => set({ rawText: e.target.value })}
        />
      ) : (
        <Select
          aria-label="Reasoning effort"
          className={cn("min-w-[110px] max-w-[180px]", stack && "max-w-none w-full text-[11.5px]")}
          disabled={effortDisabled}
          title={
            efforts.length
              ? "Reasoning effort passed to the provider"
              : "No advertised reasoning levels - the provider default runs"
          }
          value={value.effort}
          onChange={(e) => set({ effort: e.target.value })}
        >
          <option value="">
            {modelEntry?.default_reasoning ? `default (${modelEntry.default_reasoning})` : "default"}
          </option>
          {efforts.map((v) => (
            <option key={v} value={v}>
              {v}
            </option>
          ))}
          {value.effort && !efforts.includes(value.effort) && (
            <option value={value.effort}>{value.effort}</option>
          )}
        </Select>
      )}

      {agentNote && (
        <div className={cn("basis-full text-[11px] leading-[1.4] text-ink-48", stack && "basis-auto")}>
          {agentNote}
        </div>
      )}
    </div>
  );
}

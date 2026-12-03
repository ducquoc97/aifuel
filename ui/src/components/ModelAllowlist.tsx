import { X } from "lucide-react";
import { SelectorCombobox, type PickPatch } from "@/components/SelectorCombobox";
import { useModels } from "@/lib/models";
import { Segmented } from "@/components/ui/segmented";

// Which models a key may call. `null` = every model (the API omits the
// field); a list = only those exact names. Two radio choices first, and the
// searchable picker only appears once "Only selected" is chosen, so the
// common case never shows a model list.

const CHOICES = [
  { id: "all", label: "All models" },
  { id: "some", label: "Only selected" },
] as const;

export function pickedName(p: PickPatch): string {
  if (p.raw) return (p.rawText || "").trim();
  return p.model ? `${p.agent}/${p.model}` : p.agent;
}

export function ModelAllowlist({
  value,
  onChange,
  name,
}: {
  value: string[] | null;
  onChange: (next: string[] | null) => void;
  name: string;
}) {
  const { ids } = useModels();
  const integrations = ids.filter((id) => !id.includes("/"));
  const list = value ?? [];

  const add = (p: PickPatch) => {
    const id = pickedName(p);
    if (id && !list.includes(id)) onChange([...list, id]);
  };

  return (
    <div className="flex flex-col gap-2">
      <Segmented
        role="radio"
        label={`Model access for ${name}`}
        options={CHOICES}
        value={value === null ? "all" : "some"}
        onChange={(id) => onChange(id === "all" ? null : [])}
        segmentClass="w-[116px]"
      />
      {value !== null && (
        <div className="flex flex-wrap items-center gap-1.5">
          {list.map((m) => (
            <span
              key={m}
              className="inline-flex h-8 items-center gap-1 rounded-md bg-fill-3 pl-2.5 pr-1 font-mono text-xs text-ink"
            >
              {m}
              <button
                type="button"
                aria-label={`Remove ${m}`}
                className="inline-flex size-5 items-center justify-center rounded text-ink-48 hover:text-err"
                onClick={() => onChange(list.filter((x) => x !== m))}
              >
                <X className="size-3" />
              </button>
            </span>
          ))}
          <SelectorCombobox
            agent=""
            model=""
            raw={false}
            integrations={integrations}
            placeholder={list.length ? "Add another…" : "Search models…"}
            onPick={add}
            compact
          />
        </div>
      )}
    </div>
  );
}

import { useRef, useState, type DragEvent, type FormEvent } from "react";
import { GripVertical, Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Monogram } from "@/components/Monogram";
import { RowMenu, type RowMenuItem } from "@/components/RowMenu";
import { SelectorPicker, assembleSelector, parseSelector, type PickerValue } from "@/components/SelectorPicker";
import { useModels } from "@/lib/models";
import { cn } from "@/lib/utils";

// Expanded route: a flat ordered list of steps (combo) or the single rewrite
// target (alias). Each row has one ⋯ menu; reorder works by drag or by
// Move up / Move down. Every edit goes through `commit`, which saves the
// whole table and offers Undo.

export interface RouteTable {
  aliases: Record<string, string>;
  combos: Record<string, string[]>;
}

const EMPTY: PickerValue = { agent: "", model: "", effort: "", raw: false, rawText: "" };

function SelectorLabel({ sel }: { sel: string }) {
  const at = sel.lastIndexOf("@");
  const effort = at > 0 && at < sel.length - 1 ? sel.slice(at + 1) : "";
  const base = at > 0 ? sel.slice(0, at) : sel;
  return (
    <>
      <Monogram name={base} />
      <span className="min-w-0 truncate font-mono text-[12.5px] text-ink">{base}</span>
      {effort && <span className="flex-none font-mono text-xs text-ink-48">@{effort}</span>}
    </>
  );
}

export default function RouteBoard({
  kind,
  name,
  table,
  commit,
}: {
  kind: "combo" | "alias";
  name: string;
  table: RouteTable;
  commit: (fn: (t: RouteTable) => void, message: string) => Promise<void>;
}) {
  const { ids } = useModels();
  const integrations = ids.filter((id) => !id.includes("/"));
  const steps = table.combos[name] || [];
  const target = table.aliases[name] || "";

  const [picker, setPicker] = useState<PickerValue | null>(null);
  const [busy, setBusy] = useState(false);
  const dragFrom = useRef<number | null>(null);
  const [dropAt, setDropAt] = useState<number | null>(null);

  const run = async (fn: (t: RouteTable) => void, message: string) => {
    setBusy(true);
    try {
      await commit(fn, message);
    } finally {
      setBusy(false);
    }
  };

  const move = (from: number, to: number) =>
    run((t) => {
      const s = t.combos[name] || [];
      const [m] = s.splice(from, 1);
      if (m !== undefined) s.splice(to, 0, m);
    }, `Reordered ${name}.`);

  const remove = (i: number) =>
    run(
      (t) => {
        const s = t.combos[name] || [];
        // A combo needs at least one step, so removing the last deletes it.
        if (s.length <= 1) delete t.combos[name];
        else s.splice(i, 1);
      },
      steps.length <= 1 ? `Deleted ${name} (last step removed).` : `Removed step ${i + 1} from ${name}.`,
    );

  const save = async (e: FormEvent) => {
    e.preventDefault();
    const value = picker && assembleSelector(picker);
    if (!value) return;
    await run((t) => {
      if (kind === "combo") (t.combos[name] = t.combos[name] || []).push(value);
      else t.aliases[name] = value;
    }, kind === "combo" ? `Added ${value} to ${name}.` : `${name} now rewrites to ${value}.`);
    setPicker(null);
  };

  const stepMenu = (i: number): RowMenuItem[] => [
    { label: "Move up", onSelect: () => move(i, i - 1), disabled: busy || i === 0 },
    { label: "Move down", onSelect: () => move(i, i + 1), disabled: busy || i === steps.length - 1 },
    { label: "Remove step", onSelect: () => remove(i), disabled: busy },
  ];

  const onDrop = (e: DragEvent, i: number) => {
    e.preventDefault();
    const from = dragFrom.current;
    dragFrom.current = null;
    setDropAt(null);
    if (from !== null && from !== i) move(from, i);
  };

  return (
    <div className="pb-3 pl-1">
      {kind === "combo" ? (
        <ol aria-label={`Failover order for ${name}`}>
          {steps.map((s, i) => (
            <li
              key={`${i}-${s}`}
              draggable={!busy}
              onDragStart={() => (dragFrom.current = i)}
              onDragEnd={() => {
                dragFrom.current = null;
                setDropAt(null);
              }}
              onDragOver={(e) => {
                e.preventDefault();
                if (dragFrom.current !== null && dragFrom.current !== i) setDropAt(i);
              }}
              onDrop={(e) => onDrop(e, i)}
              className={cn("flex min-h-10 items-center gap-2.5 border-t border-hairline first:border-t-0", dropAt === i && "bg-ink/[0.04]")}
            >
              <GripVertical aria-hidden className="size-3.5 flex-none cursor-grab text-ink-ter max-sm:hidden" />
              <span className="w-4 flex-none text-xs tabular-nums text-ink-48">{i + 1}</span>
              <SelectorLabel sel={s} />
              <span className="ml-auto flex-none">
                <RowMenu label={`Actions for step ${i + 1} of ${name}`} items={stepMenu(i)} />
              </span>
            </li>
          ))}
        </ol>
      ) : (
        <div className="flex min-h-10 items-center gap-2.5">
          <SelectorLabel sel={target} />
          <span className="ml-auto flex-none">
            <RowMenu
              label={`Actions for alias ${name}`}
              items={[{ label: "Edit target", onSelect: () => setPicker(parseSelector(target, integrations)), disabled: busy }]}
            />
          </span>
        </div>
      )}
      {picker ? (
        <form className="mt-2 flex flex-col items-start gap-2" onSubmit={save}>
          <SelectorPicker value={picker} onChange={setPicker} rawPlaceholder="selector" />
          <div className="flex gap-2">
            <Button type="submit" variant="primary" disabled={busy || !assembleSelector(picker)}>
              {kind === "combo" ? "Add step" : "Save"}
            </Button>
            <Button variant="ghost" onClick={() => setPicker(null)}>
              Cancel
            </Button>
          </div>
        </form>
      ) : (
        kind === "combo" && (
          <Button variant="ghost" size="sm" className="mt-1 min-h-8" onClick={() => setPicker(EMPTY)}>
            <Plus /> Add step
          </Button>
        )
      )}
    </div>
  );
}

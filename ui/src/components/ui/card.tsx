import type { HTMLAttributes } from "react";
import { cn } from "@/lib/utils";

export function Card({ className, ...props }: HTMLAttributes<HTMLDivElement>) {
  return (
    <div
      className={cn(
        "bg-canvas border-[0.5px] border-line rounded-[18px] shadow-[var(--shadow-card)]",
        className,
      )}
      {...props}
    />
  );
}

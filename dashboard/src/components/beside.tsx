import type { ReactNode } from "react";

export function Beside({ id, label, children }: { id?: string; label: string; children: ReactNode }) {
  return (
    <div className="grid gap-x-4 gap-y-1 sm:grid-cols-[104px_minmax(0,1fr)]">
      <span id={id} className="text-muted-foreground sm:leading-7">
        {label}
      </span>
      <div className="grid min-w-0 gap-1">{children}</div>
    </div>
  );
}

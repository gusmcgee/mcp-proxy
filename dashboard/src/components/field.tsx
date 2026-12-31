import { type ComponentProps, type ReactNode, useId } from "react";

export const BOX =
  "h-7 w-full min-w-0 rounded-control border border-control bg-field pointer-coarse:h-10 pointer-coarse:text-base disabled:border-border disabled:text-muted-foreground";

export function Field({
  label,
  hint,
  mono = false,
  labelBeside = false,
  onValue,
  ...props
}: ComponentProps<"input"> & {
  label: string;
  hint?: ReactNode;
  mono?: boolean;
  labelBeside?: boolean;
  onValue: (value: string) => void;
}) {
  const id = useId();
  return (
    <div className={`grid content-start gap-1 ${labelBeside ? "gap-x-4 sm:grid-cols-[104px_minmax(0,1fr)]" : ""}`}>
      <label htmlFor={id} className={`text-muted-foreground ${labelBeside ? "sm:leading-7" : ""}`}>
        {label}
      </label>
      <input
        id={id}
        onChange={(event) => onValue(event.target.value)}
        aria-describedby={hint ? `${id}-hint` : undefined}
        className={`${BOX} px-2 ${mono ? "font-mono text-xs" : "pb-px"}`}
        {...props}
      />
      {hint && (
        <p id={`${id}-hint`} className={`text-hint text-muted-foreground ${labelBeside ? "sm:col-start-2" : ""}`}>
          {hint}
        </p>
      )}
    </div>
  );
}

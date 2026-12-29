import { type ComponentProps, useId } from "react";

export const BOX =
  "h-7 w-full min-w-0 rounded-control border border-control bg-field pointer-coarse:h-10 pointer-coarse:text-base disabled:border-border disabled:text-muted-foreground";

export function Field({
  label,
  hint,
  mono = false,
  onValue,
  ...props
}: ComponentProps<"input"> & {
  label: string;
  hint?: string;
  mono?: boolean;
  onValue: (value: string) => void;
}) {
  const id = useId();
  return (
    <div className="grid content-start gap-1">
      <label htmlFor={id} className="text-muted-foreground">
        {label}
      </label>
      <input
        id={id}
        onChange={(event) => onValue(event.target.value)}
        aria-describedby={hint && `${id}-hint`}
        className={`${BOX} px-2 ${mono ? "font-mono text-xs" : "pb-px"}`}
        {...props}
      />
      {hint && (
        <p id={`${id}-hint`} className="text-hint text-muted-foreground">
          {hint}
        </p>
      )}
    </div>
  );
}

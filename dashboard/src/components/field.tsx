import { type ComponentProps, useId } from "react";

/** A text field under its name. */
export function Field({ label, hint, onValue, ...props }: ComponentProps<"input"> & { label: string; hint?: string; onValue: (value: string) => void }) {
  const id = useId();
  return (
    <div className="grid content-start gap-1">
      <label htmlFor={id} className="font-medium">
        {label}
      </label>
      <input
        id={id}
        onChange={(event) => onValue(event.target.value)}
        aria-describedby={hint && `${id}-hint`}
        className="h-8 w-full min-w-0 border border-muted-foreground bg-background px-2 font-mono text-[13px] pointer-coarse:text-base"
        {...props}
      />
      {hint && (
        <p id={`${id}-hint`} className="text-muted-foreground">
          {hint}
        </p>
      )}
    </div>
  );
}

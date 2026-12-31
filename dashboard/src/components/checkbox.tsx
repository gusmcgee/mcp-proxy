import type { ComponentProps } from "react";

export function Checkbox({
  children,
  onValue,
  ...props
}: ComponentProps<"input"> & { onValue: (checked: boolean) => void }) {
  return (
    <label className="flex min-h-7 cursor-pointer items-center gap-2 pointer-coarse:min-h-10">
      <input
        type="checkbox"
        onChange={(event) => onValue(event.target.checked)}
        className="grid size-3.5 shrink-0 cursor-pointer appearance-none place-items-center rounded-sm border border-control bg-field checked:border-live checked:bg-live checked:before:mb-0.5 checked:before:h-2 checked:before:w-1 checked:before:rotate-45 checked:before:border-r-2 checked:before:border-b-2 checked:before:border-card pointer-coarse:size-5 pointer-coarse:before:scale-140"
        {...props}
      />
      {children}
    </label>
  );
}

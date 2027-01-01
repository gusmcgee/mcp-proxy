import { useId } from "react";
import { Beside } from "./beside";

export function Choice<Value>({
  label,
  options,
  value,
  onValue,
}: {
  label: string;
  options: readonly { value: Value; title: string }[];
  value: Value;
  onValue: (value: Value) => void;
}) {
  const id = useId();
  return (
    <Beside id={id} label={label}>
      <div role="radiogroup" aria-labelledby={id} className="flex flex-wrap gap-x-5">
        {options.map((one) => (
          <label key={one.title} className="flex min-h-7 cursor-pointer items-center gap-2 pointer-coarse:min-h-10">
            <input
              type="radio"
              name={id}
              checked={value === one.value}
              onChange={() => onValue(one.value)}
              className="size-3.5 shrink-0 cursor-pointer appearance-none rounded-full border border-control bg-field checked:border-4 checked:border-live pointer-coarse:size-5 pointer-coarse:checked:border-6"
            />
            {one.title}
          </label>
        ))}
      </div>
    </Beside>
  );
}

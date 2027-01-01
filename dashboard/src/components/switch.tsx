import { Fragment } from "react";
import { useSend } from "../send";
import { Problem } from "./problem";

export function Switch({
  label,
  on,
  change,
  withoutEffect = false,
}: {
  label: string;
  on: boolean;
  change: (on: boolean) => Promise<unknown>;
  withoutEffect?: boolean;
}) {
  const { send, isPending, error } = useSend(() => change(!on));
  const thumb = isPending ? "before:translate-x-[9px]" : on ? "before:translate-x-[15px]" : "before:translate-x-[3px]";
  return (
    <>
      <button
        type="button"
        role="switch"
        aria-checked={on}
        aria-disabled={isPending}
        aria-label={label}
        onClick={() => send()}
        className="flex h-6 w-6.5 cursor-pointer items-center justify-self-end rounded-control aria-disabled:cursor-default pointer-coarse:size-10"
      >
        <span
          className={`flex h-3.5 w-6.5 origin-left items-center rounded-full pointer-coarse:scale-140 before:size-2 before:rounded-full motion-safe:before:transition-transform ${thumb} ${
            on
              ? `bg-live before:bg-card ${withoutEffect ? "opacity-42" : ""}`
              : "bg-border inset-ring inset-ring-control before:bg-muted-foreground"
          }`}
        />
      </button>
      <div className="order-last col-span-full pb-2 wrap-anywhere whitespace-normal empty:hidden">
        <Problem
          what={
            <>
              <span className="font-mono text-xs">
                {label.split(/(?<=__)/).map((part) => (
                  <Fragment key={part}>
                    {part}
                    <wbr />
                  </Fragment>
                ))}
              </span>{" "}
              didn't change.
            </>
          }
          error={error}
        />
      </div>
    </>
  );
}

import type { ReactNode } from "react";
import { Refused } from "../api";

export function Sign({ className = "" }: { className?: string }) {
  return (
    <svg viewBox="0 0 13 12" className={`h-3 shrink-0 ${className}`} aria-hidden="true">
      <path d="M6.5.6 12.6 11.4H.4z" className="fill-current" />
      <path d="M6.5 4.3v3.4M6.5 9v1.2" className="stroke-card stroke-[1.4]" />
    </svg>
  );
}

export function Warning({ children }: { children: ReactNode }) {
  return (
    <span className="flex gap-2 text-problem">
      <Sign className="mt-1" />
      <span className="self-baseline">{children}</span>
    </span>
  );
}

export const InNoProfile = () => (
  <Warning>
    <span className="text-foreground">No app can use this login until it's in a profile.</span>
  </Warning>
);

export function Problem({ error, what = "" }: { error: Error | null; what?: ReactNode }) {
  const sessionEnded = error instanceof Refused && error.status === 401;
  if (!error || sessionEnded) return null;
  return (
    <p role="alert" className="flex gap-2 text-problem">
      <Sign className="mt-1" />
      <span className="min-w-0">
        {what} {error.message}
      </span>
    </p>
  );
}

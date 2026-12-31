import { Refused } from "../api";

export function Problem({ error, what = "" }: { error: Error | null; what?: string }) {
  const sessionEnded = error instanceof Refused && error.status === 401;
  if (!error || sessionEnded) return null;
  return (
    <p role="alert" className="flex gap-2 text-problem">
      <svg viewBox="0 0 13 12" className="mt-1 h-3 shrink-0" aria-hidden="true">
        <path d="M6.5.6 12.6 11.4H.4z" className="fill-current" />
        <path d="M6.5 4.3v3.4M6.5 9v1.2" className="stroke-card stroke-[1.4]" />
      </svg>
      <span className="min-w-0">
        {what} {error.message}
      </span>
    </p>
  );
}

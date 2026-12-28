import { Refused } from "../api";

/** Says what went wrong, if anything did. A session that has ended isn't said here, because the sign-in shows then. */
export function Problem({ error }: { error: Error | null }) {
  if (!error || (error instanceof Refused && error.status === 401)) return null;
  return (
    <p role="alert" className="font-medium text-problem">
      {error.message}
    </p>
  );
}

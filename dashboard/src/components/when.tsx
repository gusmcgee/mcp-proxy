import { useState } from "react";

export function When({ at }: { at: string }) {
  const [now] = useState(() => new Date());
  const date = new Date(at);
  const isToday = date.toDateString() === now.toDateString();
  const year = date.getFullYear() === now.getFullYear() ? undefined : "numeric";
  const shown = isToday
    ? date.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })
    : date.toLocaleDateString(undefined, { year, month: "short", day: "numeric" });
  return <time dateTime={at}>{shown}</time>;
}

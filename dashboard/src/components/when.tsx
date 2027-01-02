import { useSyncExternalStore } from "react";

const today = () => new Date().toDateString();
const everyMinute = (look: () => void) => {
  const timer = setInterval(look, 60_000);
  return () => clearInterval(timer);
};

export function When({ at }: { at: string }) {
  const now = new Date(useSyncExternalStore(everyMinute, today));
  const date = new Date(at);
  const isToday = date.toDateString() === now.toDateString();
  const year = date.getFullYear() === now.getFullYear() ? undefined : "numeric";
  const shown = isToday
    ? date.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })
    : date.toLocaleDateString(undefined, { year, month: "short", day: "numeric" });
  return <time dateTime={at}>{shown}</time>;
}

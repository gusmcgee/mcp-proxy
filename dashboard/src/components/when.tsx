import { useSyncExternalStore } from "react";

const today = () => new Date().toDateString();
const everyMinute = (look: () => void) => {
  const timer = setInterval(look, 60_000);
  return () => clearInterval(timer);
};

export function When({ at, withTime = false }: { at: string; withTime?: boolean }) {
  const now = new Date(useSyncExternalStore(everyMinute, today));
  const date = new Date(at);
  const isToday = date.toDateString() === now.toDateString();
  const year = date.getFullYear() === now.getFullYear() ? undefined : "numeric";
  const day = date.toLocaleDateString(undefined, { year, month: "short", day: "numeric" });
  const time = date.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
  return <time dateTime={at}>{isToday ? time : withTime ? `${day}, ${time}` : day}</time>;
}

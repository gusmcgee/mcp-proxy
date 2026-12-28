import { queryOptions, useMutation } from "@tanstack/react-query";
import { type MouseEvent, useEffect, useId, useState } from "react";
import { api, queryClient } from "../api";
import type { components } from "../api.gen";
import { Problem } from "../components/problem";
import { Button } from "../components/ui/button";
import { useSend } from "../send";

type Types = components["schemas"];

export const profilesQuery = queryOptions({
  queryKey: ["profiles"],
  queryFn: async () => (await api.GET("/api/profiles")).data!,
});

/** A profile between the apps that use it and the servers they get. */
export function Profile({ name, url, apps, servers }: Types["Profile"]) {
  const id = useId();
  const copy = useCopy(url);
  const path = url.indexOf("/p/");
  return (
    <section aria-labelledby={id} className="panel grid gap-x-7 gap-y-4 p-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,20rem)_minmax(0,1fr)]">
      <div className="panel self-start bg-muted p-3 pt-0 lg:col-start-2">
        <h2 id={id} className="py-1 text-base leading-6 wrap-anywhere">
          {name}
        </h2>
        <div className="flex items-end justify-between gap-3">
          {/* A click selects all of it. If it takes two lines, the ID stays in one piece. */}
          <p className="font-mono text-xs wrap-anywhere select-all">
            {url.slice(0, path)}
            <wbr />
            {url.slice(path)}
          </p>
          <Button variant="outline" className="min-w-16" onClick={() => copy.mutate()}>
            {copy.isSuccess ? "Copied" : "Copy"}
          </Button>
        </div>
        <Problem error={copy.error} />
      </div>
      <div className="lg:col-start-1 lg:row-start-1">
        <h3 className="lg:sr-only">Apps</h3>
        {apps.length > 0 ? (
          <ul className="wires-right">
            {apps.map((app) => (
              <App key={app.id} {...app} />
            ))}
          </ul>
        ) : (
          <p className="py-1.5 text-muted-foreground">No apps yet. Give the URL to one, and it signs in through your browser.</p>
        )}
      </div>
      <div className="lg:col-start-3">
        <h3 className="lg:sr-only">Servers</h3>
        {servers.length > 0 ? (
          <ul className="wires-left">
            {servers.map((server) => (
              <li key={server.name} className="flex flex-wrap items-baseline gap-x-3">
                <span className="font-mono text-[13px] leading-8 font-semibold wrap-anywhere">{server.name}</span>
                <span className="font-mono text-xs wrap-anywhere text-muted-foreground">{server.url}</span>
              </li>
            ))}
          </ul>
        ) : (
          <p className="py-1.5 text-muted-foreground">No servers yet</p>
        )}
      </div>
    </section>
  );
}

function App({ id, name, connected_at, last_used_at }: Types["ConnectedApp"]) {
  const about = useId();
  const { send, isPending, error } = useSend(async () => {
    await api.DELETE("/api/apps/{id}", { params: { path: { id } } });
    await queryClient.invalidateQueries(profilesQuery);
  });
  // The next app moves up into this one's place, where the second click of two would remove it too.
  const remove = (event: MouseEvent) => event.detail < 2 && send();
  return (
    <li className="pb-2 last:pb-0">
      <div className="flex items-start justify-between gap-3">
        <p id={`${about}-name`} className="min-w-0 py-1 text-base leading-6 font-medium wrap-anywhere">{name}</p>
        <Button variant="outline" aria-describedby={`${about}-name ${about}-dates`} disabled={isPending} onClick={remove}>
          Remove
        </Button>
      </div>
      <p id={`${about}-dates`} className="flex flex-wrap gap-x-3 text-muted-foreground">
        <span>
          Connected <Time at={connected_at} />
        </span>
        <span>{last_used_at ? <>Last used <Time at={last_used_at} /></> : "Not used yet"}</span>
      </p>
      <Problem error={error} />
    </li>
  );
}

/** A moment, with the year if it isn't this one. */
function Time({ at }: { at: string }) {
  const [thisYear] = useState(() => new Date().getFullYear());
  const date = new Date(at);
  const year = date.getFullYear() === thisYear ? undefined : "numeric";
  return <time dateTime={at}>{date.toLocaleString(undefined, { year, month: "short", day: "numeric", hour: "numeric", minute: "2-digit" })}</time>;
}

/** Copies a text, and says so for two seconds. */
function useCopy(text: string) {
  const copy = useMutation({
    mutationFn: () =>
      navigator.clipboard.writeText(text).catch(() => {
        throw new Error("Your browser didn't allow that. Copy it by hand.");
      }),
  });
  const { isSuccess, reset } = copy;
  useEffect(() => {
    if (!isSuccess) return;
    const timer = setTimeout(reset, 2000);
    return () => clearTimeout(timer);
  }, [isSuccess, reset]);
  return copy;
}

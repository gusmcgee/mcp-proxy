import { queryOptions, useMutation } from "@tanstack/react-query";
import { type MouseEvent, useEffect, useId, useState } from "react";
import { api, queryClient } from "../api";
import type * as Api from "../api.gen";
import { Problem } from "../components/problem";
import { Button } from "../components/button";
import { useSend } from "../send";

export const profilesQuery = queryOptions({
  queryKey: ["profiles"],
  queryFn: () => api("GET /api/profiles"),
});

export function Profile({ name, url, apps, servers }: Api.Profile) {
  const id = useId();
  const copy = useCopy(url);
  const path = url.indexOf("/p/");
  return (
    <section aria-labelledby={id} className="panel">
      <div className="flex flex-wrap items-baseline gap-x-4 gap-y-1 border-b border-border px-3 py-1.5">
        <h2 id={id} className="min-w-0 text-base wrap-anywhere">
          {name}
        </h2>
        <p className="min-w-0 font-mono text-xs wrap-anywhere select-all">
          {url.slice(0, path)}
          <wbr />
          {url.slice(path)}
        </p>
        <Problem error={copy.error} />
        <Button variant="outline" className="ml-auto min-w-19" onClick={() => copy.mutate()}>
          {copy.isSuccess ? "Copied" : "Copy URL"}
        </Button>
      </div>
      <div className="grid gap-x-8 gap-y-3 px-3 py-2 lg:grid-cols-2">
        <div>
          <h3 className="font-normal text-muted-foreground">Apps</h3>
          {apps.length > 0 ? (
            <ul>
              {apps.map((app) => (
                <App key={app.id} {...app} />
              ))}
            </ul>
          ) : (
            <p className="py-1.5">None yet. Give the URL to one, and it signs in through your browser.</p>
          )}
        </div>
        <div>
          <h3 className="font-normal text-muted-foreground">Servers</h3>
          {servers.length > 0 ? (
            <ul>
              {servers.map((server) => (
                <li key={server.name} className="flex flex-wrap items-baseline gap-x-4 py-1.5 lg:grid lg:grid-cols-[16ch_minmax(0,1fr)]">
                  <span className="font-semibold wrap-anywhere">{server.name}</span>
                  <span className="font-mono text-xs wrap-anywhere">{server.url}</span>
                </li>
              ))}
            </ul>
          ) : (
            <p className="py-1.5">None yet</p>
          )}
        </div>
      </div>
    </section>
  );
}

function App({ id, name, connected_at, last_used_at }: Api.ConnectedApp) {
  const about = useId();
  const { send, isPending, error } = useSend(async () => {
    await api("DELETE /api/apps/{id}", { path: { id } });
    await queryClient.invalidateQueries(profilesQuery);
  });
  // The next app moves up into this one's place, where the second click of two would remove it too.
  const remove = (event: MouseEvent) => event.detail < 2 && send();
  return (
    <li className="grid min-h-8 grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 sm:grid-cols-[minmax(0,1fr)_minmax(0,2fr)_auto]">
      <p id={`${about}-name`} className="font-semibold wrap-anywhere">{name}</p>
      <p id={`${about}-dates`} className="flex flex-wrap gap-x-4 text-muted-foreground max-sm:row-start-2">
        <span>
          Connected <Time at={connected_at} />
        </span>
        <span>{last_used_at ? <>Last used <Time at={last_used_at} /></> : "Not used yet"}</span>
      </p>
      <Button small variant="outline" aria-describedby={`${about}-name ${about}-dates`} disabled={isPending} onClick={remove}>
        Remove
      </Button>
      <div className="col-span-full empty:hidden">
        <Problem error={error} />
      </div>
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

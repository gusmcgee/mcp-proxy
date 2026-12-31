import { useMutation } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useEffect } from "react";
import type * as Api from "../api.gen";
import { Button } from "../components/button";
import { Problem } from "../components/problem";
import { App } from "./app";

const COLUMNS = "sm:grid sm:grid-cols-[minmax(0,180px)_minmax(0,1fr)] sm:gap-x-4 mx-px border-b border-border px-3";

export function Profile({ id, name, url, apps, servers }: Api.Profile) {
  return (
    <section aria-label={name}>
      <div className="flex flex-wrap items-center gap-x-6 gap-y-1 py-2 pl-[13px]">
        {apps.length > 0 ? (
          <>
            <p className="text-muted-foreground max-sm:w-full">These apps get the servers below</p>
            <ul aria-label="Apps" className="contents">
              {apps.map((app) => (
                <App key={app.id} profile={name} {...app} />
              ))}
            </ul>
          </>
        ) : (
          <p>No apps yet. Give one this URL, and it signs in through your browser.</p>
        )}
        <CopyUrl url={url} />
      </div>
      {servers.length > 0 ? (
        <>
          <div className={`${COLUMNS} text-muted-foreground max-sm:hidden sm:leading-7`}>
            <span>Name</span>
            <span>Server</span>
          </div>
          <ul aria-label="Servers">
            {servers.map((server) => (
              <li key={server.name} className={`${COLUMNS} items-baseline py-1.5 hover:bg-card sm:pb-[5px]`}>
                <p className="font-semibold wrap-anywhere">{server.name}</p>
                <p className="font-mono text-xs leading-4.5 wrap-anywhere text-muted-foreground">
                  {server.url.replace(/^https:\/\//, "")}
                </p>
              </li>
            ))}
          </ul>
        </>
      ) : (
        <p className="border-t border-border px-3 mx-px py-1.5">
          No servers yet.{" "}
          <Link to="/profiles/$profile/add-server" params={{ profile: id }} className="underline">
            Add one
          </Link>
        </p>
      )}
    </section>
  );
}

const COPIED_SHOWS_FOR = 2000;

function CopyUrl({ url }: { url: string }) {
  const { mutate, error, isSuccess, reset } = useMutation({
    mutationFn: () =>
      navigator.clipboard.writeText(url).catch(() => {
        throw new Error("Your browser didn't allow that. Copy it by hand.");
      }),
  });
  useEffect(() => {
    if (!isSuccess) return;
    const timer = setTimeout(reset, COPIED_SHOWS_FOR);
    return () => clearTimeout(timer);
  }, [isSuccess, reset]);
  const path = url.indexOf("/p/");
  return (
    <div className="flex min-w-0 items-center gap-x-3 gap-y-1 max-sm:w-full max-sm:justify-between sm:ml-auto sm:flex-wrap sm:justify-end">
      <Problem error={error} />
      <p className="font-mono text-xs wrap-anywhere text-muted-foreground select-all">
        {url.slice(0, path)}
        <wbr />
        {url.slice(path)}
      </p>
      <Button variant="outline" className="min-w-19" onClick={() => mutate()}>
        {isSuccess ? "Copied" : "Copy URL"}
      </Button>
    </div>
  );
}

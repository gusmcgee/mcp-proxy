import { useMutation } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useEffect, useState } from "react";
import type * as Api from "../api.gen";
import { Button } from "../components/button";
import { Problem } from "../components/problem";
import { App } from "./app";
import { LoginRow } from "./login";
import { columnsFor, EFFECTS, type Login, type LoginHere, inOrderByServer, loginsOf, shortAddress } from "./logins";
import { Tools } from "./tools";

export function Profile({ profile, logins }: { profile: Api.Profile; logins: Login[] }) {
  const { id, name, url, apps } = profile;
  const here = loginsOf(profile, logins);
  return (
    <section aria-label={name}>
      <div className="flex flex-wrap items-center gap-x-6 gap-y-1 py-2 pl-[13px]">
        {apps.length > 0 ? (
          <>
            <p className="text-muted-foreground max-sm:w-full">These apps get the tools below</p>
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
      {here.length > 0 ? (
        <Logins profile={profile} logins={here} />
      ) : (
        <p className="border-t border-border px-3 mx-px py-1.5">
          No logins yet.{" "}
          <Link to="/profiles/$profile/add-server" params={{ profile: id }} className="underline">
            Add one
          </Link>
        </p>
      )}
    </section>
  );
}

function Logins({ profile, logins }: { profile: Api.Profile; logins: LoginHere[] }) {
  const [opened, setOpened] = useState<number[]>([]);
  const columns = columnsFor(logins);
  const heads = [
    ["Login", "minmax(0,200px)"],
    ["Server", "minmax(0,280px)"],
    ...(columns.account ? [["Account", "minmax(0,280px)"]] : []),
    ...(columns.problem ? [["Problem", "150px"]] : []),
    ...EFFECTS.map(({ title }) => [title, "max-content"]),
    ["", "1fr"],
  ];
  return (
    <div className="lg:grid lg:gap-x-4" style={{ gridTemplateColumns: heads.map(([, width]) => width).join(" ") }}>
      <div className="mx-px grid-cols-subgrid border-b border-border pr-9 pl-3 leading-7 text-muted-foreground max-lg:hidden lg:col-span-full lg:grid">
        {heads.map(([head]) => (
          <span key={head}>{head}</span>
        ))}
      </div>
      {inOrderByServer(logins).map((group) => {
        const ids = group.map(({ id }) => id);
        const open = opened.some((id) => ids.includes(id));
        const openOrClose = () => setOpened(open ? opened.filter((id) => !ids.includes(id)) : [...opened, ...ids]);
        return (
          <div
            key={Math.min(...ids)}
            className={`lg:col-span-full lg:grid lg:grid-cols-subgrid ${open ? "my-2 panel lg:[.panel+&]:mt-0" : "mx-px border-b border-border hover:bg-card"}`}
          >
            <div className="relative lg:col-span-full lg:grid lg:grid-cols-subgrid">
              <ul
                aria-label={`Logins on ${shortAddress(group[0]!.server)}`}
                className="lg:col-span-full lg:grid lg:grid-cols-subgrid"
              >
                {group.map((login) => (
                  <LoginRow key={login.id} {...{ login, profile, open, columns }} onOpen={openOrClose} />
                ))}
              </ul>
              {group[0]!.tools.length > 0 && <Chevron open={open} />}
            </div>
            {open && (
              <div className="min-w-0 lg:col-span-full">
                <Tools profile={profile.id} logins={group} />
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}

function Chevron({ open }: { open: boolean }) {
  return (
    <svg
      viewBox="0 0 14 14"
      aria-hidden="true"
      className="pointer-events-none absolute top-1/2 right-3 size-3.5 -translate-y-1/2 fill-none stroke-muted-foreground stroke-[1.6]"
    >
      <path d={open ? "M3 9l4-4 4 4" : "M3 5l4 4 4-4"} strokeLinecap="round" strokeLinejoin="round" />
    </svg>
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

import { useQuery } from "@tanstack/react-query";
import { createRootRoute, Link, Outlet, useLocation } from "@tanstack/react-router";
import { Activity, useState } from "react";
import { stateQuery, TEN_SECONDS } from "../api";
import { Problem, Sign } from "../components/problem";
import { newsQuery } from "../activity/calls";
import { Button } from "../components/button";
import { loginsQuery } from "../home/logins";
import { SignIn, SignOut } from "../sign-in";

export const rootRoute = createRootRoute({ component: Layout, notFoundComponent: NotFound });

function Layout() {
  const { data: state, failureReason, refetch } = useQuery(stateQuery);
  const signedIn = state === "signed_in";
  const [opened, setOpened] = useState(false);
  if (signedIn && !opened) setOpened(true);
  return (
    <>
      <header className="flex min-h-11 items-center justify-between gap-2 sm:gap-3 border-b border-border bg-card px-3 sm:px-[max(20px,calc((100%-2360px)/2))]">
        <h1 className="text-base">
          <Link to="/" aria-label="MCP Trunk" className="flex items-center gap-2">
            <svg viewBox="0 0 26 26" className="size-5.5" aria-hidden="true">
              <path d="M2 5h6l5 8M2 21h6l5-8M13 13h11" className="fill-none stroke-foreground stroke-2" />
              <circle cx="13" cy="13" r="4.5" className="fill-live" />
            </svg>
            <span className={signedIn ? "max-sm:hidden" : ""}>MCP Trunk</span>
          </Link>
        </h1>
        {signedIn && <Pages />}
        {signedIn && <SignOut />}
      </header>
      <main className="mx-auto max-w-600 px-3 pt-3 pb-6 sm:px-5">
        {!state && failureReason && (
          <div className="grid justify-items-start gap-3">
            <Problem error={failureReason} />
            <Button onClick={() => void refetch()}>Try again</Button>
          </div>
        )}
        {state && !signedIn && <SignIn firstVisit={state === "first_visit"} />}
        {opened && (
          <Activity mode={signedIn ? "visible" : "hidden"}>
            <Outlet />
          </Activity>
        )}
      </main>
    </>
  );
}

function Pages() {
  const path = useLocation({ select: ({ pathname }) => pathname });
  const { data: logins = [] } = useQuery({ ...loginsQuery, refetchInterval: TEN_SECONDS });
  const { data: news } = useQuery(newsQuery);
  const broken = logins.filter(({ problem }) => problem).length;
  const look =
    "flex h-7 items-center rounded-control px-1.5 font-medium text-muted-foreground hover:bg-muted sm:px-2.5 aria-[current]:bg-muted aria-[current]:text-foreground pointer-coarse:h-9";
  return (
    <nav aria-label="Pages" className="mr-auto flex sm:ml-4 sm:gap-1">
      <Link to="/" aria-current={/^\/(profiles\/|$)/.test(path) ? "page" : undefined} className={look}>
        Profiles
      </Link>
      <Link to="/logins" aria-current={/^\/(logins|new-login)$/.test(path) ? "page" : undefined} className={look}>
        Logins
        <WithAProblem count={broken} />
      </Link>
      <Link to="/activity" aria-current={path === "/activity" ? "page" : undefined} className={look}>
        Activity
        <WithAProblem count={news?.problems ?? 0} />
      </Link>
    </nav>
  );
}

function WithAProblem({ count }: { count: number }) {
  return (
    count > 0 && (
      <span className="ml-1.5 flex items-center gap-1 text-problem">
        <Sign />
        {count}
        <span className="sr-only">with a problem</span>
      </span>
    )
  );
}

export function NotFound() {
  return (
    <>
      <h2 className="text-base">There's no page here</h2>
      <p className="mt-1">
        <Link to="/" className="underline">
          Go to the start page
        </Link>
      </p>
    </>
  );
}

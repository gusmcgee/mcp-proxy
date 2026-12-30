import { useQuery } from "@tanstack/react-query";
import { createRootRoute, Link, Outlet } from "@tanstack/react-router";
import { Activity, useState } from "react";
import { stateQuery } from "../api";
import { Problem } from "../components/problem";
import { Button } from "../components/button";
import { SignIn, SignOut } from "../sign-in";

export const rootRoute = createRootRoute({ component: Layout, notFoundComponent: NotFound });

function Layout() {
  const { data: state, failureReason, refetch } = useQuery(stateQuery);
  const signedIn = state === "signed_in";
  const [opened, setOpened] = useState(false);
  if (signedIn && !opened) setOpened(true);
  return (
    <>
      <header className="flex min-h-11 items-center justify-between gap-3 border-b border-border bg-card px-3 sm:px-[max(20px,calc((100%-2360px)/2))]">
        <h1 className="text-base">
          <Link to="/" className="flex items-center gap-2">
            <svg viewBox="0 0 26 26" className="size-5.5" aria-hidden="true">
              <path d="M2 5h6l5 8M2 21h6l5-8M13 13h11" className="fill-none stroke-foreground stroke-2" />
              <circle cx="13" cy="13" r="4.5" className="fill-live" />
            </svg>
            mcp-proxy
          </Link>
        </h1>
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
        {/* When a session ends, the page stays as it is behind the sign-in, with what was typed in its forms. */}
        {opened && (
          <Activity mode={signedIn ? "visible" : "hidden"}>
            <Outlet />
          </Activity>
        )}
      </main>
    </>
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

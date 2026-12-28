import { createRootRoute, Link, Outlet } from "@tanstack/react-router";

export const Route = createRootRoute({ component: Layout, notFoundComponent: NotFound });

function Layout() {
  return (
    <>
      <header className="flex items-center border-b border-border bg-card px-5 py-2.5">
        <h1 className="text-lg leading-7">
          <Link to="/" className="inline-flex items-center gap-2">
            <svg viewBox="0 0 26 26" className="size-6" aria-hidden="true">
              <path d="M2 5h6l5 8M2 21h6l5-8M13 13h11" className="fill-none stroke-foreground stroke-2" />
              <circle cx="13" cy="13" r="4.5" className="fill-live" />
            </svg>
            mcp-proxy
          </Link>
        </h1>
      </header>
      <main className="p-5">
        <Outlet />
      </main>
    </>
  );
}

function NotFound() {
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

import { QueryClientProvider } from "@tanstack/react-query";
import { createRouter, RouterProvider } from "@tanstack/react-router";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { queryClient } from "./api";
import "./index.css";
import { activityRoute } from "./routes/activity";
import { approveRoute } from "./routes/approve";
import { homeRoute, profileRoute } from "./routes/home";
import { loginsRoute } from "./routes/logins";
import { newLoginForProfileRoute, newLoginRoute } from "./routes/new-login";
import { rootRoute } from "./routes/root";
import { signedInRoute } from "./routes/signed-in";

const router = createRouter({
  routeTree: rootRoute.addChildren([
    homeRoute,
    profileRoute,
    newLoginForProfileRoute,
    loginsRoute,
    newLoginRoute,
    activityRoute,
    approveRoute,
    signedInRoute,
  ]),
  // TanStack Router would write `1e3` in an address back as `1000`.
  parseSearch: (text) => ({ text }),
  stringifySearch: ({ text }) => text ?? "",
});

declare module "@tanstack/react-router" {
  interface Register {
    router: typeof router;
  }
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
    </QueryClientProvider>
  </StrictMode>,
);

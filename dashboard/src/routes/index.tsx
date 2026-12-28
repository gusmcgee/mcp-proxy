import { createFileRoute } from "@tanstack/react-router";

export const Route = createFileRoute("/")({ component: Home });

/** Empty until there are profiles to show. */
function Home() {
  return null;
}

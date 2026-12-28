import { useMutation, useQuery } from "@tanstack/react-query";
import { createFileRoute, useLocation } from "@tanstack/react-router";
import { useState } from "react";
import { api, Refused } from "../api";
import type { components } from "../api.gen";
import { Problem } from "../components/problem";
import { Button } from "../components/ui/button";

export const Route = createFileRoute("/approve")({ component: Approve });

type Approval = components["schemas"]["Approval"];

/** An app opens this page in the browser to ask for access to a profile. The query is its request. */
function Approve() {
  const query = useLocation({ select: ({ searchStr }) => searchStr.slice(1) });
  const asked = useQuery({
    queryKey: ["approval", query],
    queryFn: async () => (await api.GET("/api/approval", { querySerializer: () => query })).data!,
    // An answer uses the request up. Asking about it again would turn "Approved" into an error.
    staleTime: Infinity,
  });
  const answer = useMutation({
    mutationFn: async (approve: boolean) => (await api.POST("/api/approval", { body: { query, approve } })).data!,
    onSuccess: ({ go }) => location.assign(go),
    onError: () => setSent(false),
  });
  // `answer.isPending` comes too late to stop a double click from sending twice.
  const [sent, setSent] = useState(false);
  const send = (approve: boolean) => {
    setSent(true);
    answer.mutate(approve);
  };

  // `failureReason` is there while it's still trying, too.
  const problem = asked.failureReason ?? answer.error;
  const invalid = problem instanceof Refused && problem.status === 422;
  if (!asked.data && !problem) return null;
  return (
    <section className="mx-auto max-w-md space-y-4 panel p-5 wrap-anywhere">
      {asked.data && !invalid && <Asked {...asked.data} />}
      <Problem error={problem} />
      {invalid && <p>Start again in the app.</p>}
      {asked.data && !invalid && !answer.isSuccess && (
        <div className="flex gap-2">
          <Button disabled={sent} onClick={() => send(true)}>
            Approve
          </Button>
          <Button variant="outline" disabled={sent} onClick={() => send(false)}>
            Decline
          </Button>
        </div>
      )}
      {/* The page stays if the app's address opens a program. */}
      {answer.isSuccess && <output className="block">{answer.variables ? "Approved. Go back to the app." : "Declined. The app gets no access."}</output>}
    </section>
  );
}

function Asked({ app, profile, servers, returns_to }: Approval) {
  return (
    <>
      <div>
        <h2 className="overflow-clip text-lg leading-6">
          Approve <bdi>{app}</bdi>?
        </h2>
        <p className="mt-1 text-muted-foreground">The app chose this name itself. Approve it only if you just connected it.</p>
      </div>
      <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 border-y border-border py-3 [&_dt]:text-muted-foreground">
        <dt>Profile</dt>
        <dd>
          <bdi>{profile}</bdi>
        </dd>
        <dt>Servers</dt>
        <dd>
          {servers.length ? (
            <ul className="font-mono text-[13px]">
              {servers.map((server) => (
                <li key={server}>{server}</li>
              ))}
            </ul>
          ) : (
            "None, so the app won't have any tools yet"
          )}
        </dd>
        <dt>Returns to</dt>
        <dd>{place(returns_to)}</dd>
      </dl>
    </>
  );
}

/** Where an address leads, as far as it matters for trusting it. */
function place(address: string) {
  const url = URL.parse(address);
  // Other addresses open a program, and their host means nothing.
  if (!url || !["http:", "https:"].includes(url.protocol)) return address;
  // `URL` has already written every form of a loopback address in one way.
  return /^(localhost|127\.[\d.]+|\[::1\])$/.test(url.hostname) ? "An app on this computer" : url.host;
}

import { useQuery } from "@tanstack/react-query";
import { createRoute, useLocation } from "@tanstack/react-router";
import { type FormEvent, useEffect, useState } from "react";
import { api, Refused } from "../api";
import type { Approval } from "../api.gen";
import { Field } from "../components/field";
import { Problem } from "../components/problem";
import { Button } from "../components/button";
import { useSend } from "../send";
import { rootRoute } from "./root";

export const approveRoute = createRoute({ getParentRoute: () => rootRoute, path: "/approve", component: Approve });

/** How long the page has to be in front before you can approve. The second click of two comes sooner. */
const MOMENT = 1000;

/** An app opens this page in the browser to ask for access to a profile. The query is its request. */
function Approve() {
  const query = useLocation({ select: ({ searchStr }) => searchStr.slice(1) });
  const asked = useQuery({
    queryKey: ["approval", query],
    queryFn: () => api("GET /api/approval", { query }),
    // An answer uses the request up. Asking about it again would turn "Approved" into an error.
    staleTime: Infinity,
  });
  const [approved, setApproved] = useState<boolean>();
  const { send, isPending, error } = useSend(async (answer: { approve: boolean; name?: string }) => {
    const { go } = await api("POST /api/approval", { body: { query, ...answer } });
    setApproved(answer.approve);
    location.assign(go);
  });

  // `failureReason` is there while it's still trying, too.
  const problem = asked.failureReason ?? error;
  // The request can't be approved any more. A name that's taken has another status.
  const invalid = problem instanceof Refused && problem.status === 422;
  if (!asked.data && !problem) return null;
  return (
    <section className="mx-auto max-w-md sm:mt-[12vh] space-y-4 panel p-4 wrap-anywhere">
      {asked.data && !invalid && <Asked {...asked.data} />}
      {asked.data && !invalid && approved === undefined && (
        <Answer suggestion={asked.data.name} isPending={isPending} problem={problem} onApprove={(name) => send({ approve: true, name })} onDecline={() => send({ approve: false })} />
      )}
      {(!asked.data || invalid) && <Problem error={problem} />}
      {invalid && <p>Start again in the app.</p>}
      {/* The page stays if the app's address opens a program. */}
      {approved !== undefined && <output className="block">{approved ? "Approved. Go back to the app." : "Declined. The app gets no access."}</output>}
    </section>
  );
}

function Asked({ says, profile, logins, returns_to }: Approval) {
  return (
    <>
      <div>
        <h2 className="overflow-clip text-lg leading-6">
          Approve <bdi>{says}</bdi>?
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
          {logins.length ? (
            <ul>
              {logins.map(({ name }) => (
                <li key={name}>{name}</li>
              ))}
            </ul>
          ) : (
            "None, so the app won't have any tools yet"
          )}
        </dd>
        <dt>Returns to</dt>
        <dd>{place(returns_to)}</dd>
      </dl>
      <p className="text-muted-foreground">What you change in this profile later reaches this app too.</p>
    </>
  );
}

function Answer({ suggestion, isPending, problem, onApprove, onDecline }: { suggestion: string; isPending: boolean; problem: Error | null; onApprove: (name: string) => void; onDecline: () => void }) {
  const [name, setName] = useState(suggestion);
  const ready = useInFront();

  function submit(event: FormEvent) {
    event.preventDefault();
    onApprove(name);
  }

  return (
    <form onSubmit={submit} className="grid gap-4">
      <Field label="Name" hint="Shown in the dashboard. Add which computer it's on if you use it on several." value={name} onValue={setName} readOnly={isPending} autoComplete="off" required />
      <Problem error={problem} />
      <div className="flex justify-end gap-2">
        <Button variant="outline" disabled={isPending} onClick={onDecline}>
          Decline
        </Button>
        <Button type="submit" disabled={isPending || !ready}>
          Approve
        </Button>
      </div>
    </form>
  );
}

/**
 * Whether the page has been in front for a moment. Another page could ask for a double click and take its window away
 * after the first one, so that the second one lands here.
 */
function useInFront() {
  const [ready, setReady] = useState(false);
  useEffect(() => {
    let timer: number;
    function start() {
      clearTimeout(timer);
      setReady(false);
      if (document.visibilityState === "visible" && document.hasFocus()) timer = window.setTimeout(() => setReady(true), MOMENT);
    }
    start();
    window.addEventListener("focus", start);
    window.addEventListener("blur", start);
    document.addEventListener("visibilitychange", start);
    return () => {
      clearTimeout(timer);
      window.removeEventListener("focus", start);
      window.removeEventListener("blur", start);
      document.removeEventListener("visibilitychange", start);
    };
  }, []);
  return ready;
}

/** Where an address leads, as far as it matters for trusting it. */
function place(address: string) {
  const url = URL.parse(address);
  // Other addresses open a program, and their host means nothing.
  if (!url || !["http:", "https:"].includes(url.protocol)) return address;
  // `URL` has already written every form of a loopback address in one way.
  return /^(localhost|127\.[\d.]+|\[::1\])$/.test(url.hostname) ? `An app on this computer (${url.host})` : url.host;
}

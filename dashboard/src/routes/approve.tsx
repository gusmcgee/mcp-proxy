import { useQuery } from "@tanstack/react-query";
import { createRoute, useLocation } from "@tanstack/react-router";
import { type FormEvent, useEffect, useState } from "react";
import { api, Refused, TEN_SECONDS } from "../api";
import type { Approval } from "../api.gen";
import { Field } from "../components/field";
import { Problem, Warning } from "../components/problem";
import { Button } from "../components/button";
import { PROBLEMS } from "../home/logins";
import { useSend } from "../send";
import { rootRoute } from "./root";

export const approveRoute = createRoute({ getParentRoute: () => rootRoute, path: "/approve", component: Approve });

const LONGER_THAN_A_DOUBLE_CLICK = 1000;
const MOST_TOOLS_SHOWN_AT_ONCE = 10;

function Approve() {
  const query = useLocation({ select: ({ searchStr }) => searchStr.slice(1) });
  const [approved, setApproved] = useState<boolean>();
  const { send, isPending, error } = useSend(async (answer: { approve: boolean; name?: string }) => {
    const { go } = await api("POST /api/approval", { body: { query, ...answer } });
    setApproved(answer.approve);
    location.assign(go);
  });

  const unanswered = !isPending && approved === undefined;
  const asked = useQuery({
    queryKey: ["approval", query],
    queryFn: () => api("GET /api/approval", { rawQuery: query }),
    refetchInterval: TEN_SECONDS,
    enabled: unanswered,
  });

  const problem = (unanswered ? asked.failureReason : null) ?? error;
  const cantBeApproved = problem instanceof Refused && problem.status === 422;
  if (!asked.data && !problem) return null;
  return (
    <section className="mx-auto max-w-md sm:mt-[12vh] space-y-4 panel p-4 wrap-anywhere">
      {asked.data && !cantBeApproved && <Asked {...asked.data} />}
      {asked.data && !cantBeApproved && approved === undefined && (
        <Answer
          suggestion={asked.data.name}
          isPending={isPending}
          problem={problem}
          onApprove={(name) => send({ approve: true, name })}
          onDecline={() => send({ approve: false })}
        />
      )}
      {(!asked.data || cantBeApproved) && <Problem error={problem} />}
      {cantBeApproved && <p>Start again in the app.</p>}
      {approved !== undefined && (
        <output className="block">
          {approved ? "Approved. Go back to the app." : "Declined. The app gets no access."}
        </output>
      )}
    </section>
  );
}

function Asked({ says, profile, logins, can_change, returns_to }: Approval) {
  return (
    <>
      <div>
        <h2 className="overflow-clip text-lg leading-6">
          Approve <bdi>{says}</bdi>?
        </h2>
        <p className="mt-1 text-muted-foreground">
          The app chose this name itself. Approve it only if you just connected it.
        </p>
      </div>
      <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 border-y border-border py-3 [&_dt]:text-muted-foreground">
        <dt>Profile</dt>
        <dd>
          <bdi>{profile}</bdi>
        </dd>
        <dt>Logins</dt>
        <dd>
          {logins.length ? (
            <ul>
              {logins.map(({ name, account, problem }) => (
                <li key={name} className="flex flex-wrap gap-x-4">
                  {name}
                  {account && <bdi className="text-muted-foreground">{account}</bdi>}
                  {problem && <Warning>{PROBLEMS[problem]}</Warning>}
                </li>
              ))}
            </ul>
          ) : (
            "None, so the app won't have any tools yet"
          )}
        </dd>
        {can_change.length > 0 && (
          <>
            <dt>Can change or delete</dt>
            <dd>
              <details open={can_change.length <= MOST_TOOLS_SHOWN_AT_ONCE}>
                <summary className="cursor-pointer">
                  {can_change.length} {can_change.length === 1 ? "tool" : "tools"}
                </summary>
                <ul className="font-mono text-xs leading-5">
                  {can_change.map((tool) => (
                    <li key={tool}>{tool}</li>
                  ))}
                </ul>
              </details>
            </dd>
          </>
        )}
        <dt>Returns to</dt>
        <dd>{whereItLeads(returns_to)}</dd>
      </dl>
    </>
  );
}

function Answer({
  suggestion,
  isPending,
  problem,
  onApprove,
  onDecline,
}: {
  suggestion: string;
  isPending: boolean;
  problem: Error | null;
  onApprove: (name: string) => void;
  onDecline: () => void;
}) {
  const [name, setName] = useState(suggestion);
  const ready = useInFrontForAMoment();

  function submit(event: FormEvent) {
    event.preventDefault();
    onApprove(name);
  }

  return (
    <form onSubmit={submit} className="grid gap-4">
      <Field
        label="Name"
        hint="Shown in the dashboard. Add which computer it's on if you use it on several."
        value={name}
        onValue={setName}
        readOnly={isPending}
        autoComplete="off"
        required
      />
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

function useInFrontForAMoment() {
  const [ready, setReady] = useState(false);
  useEffect(() => {
    let timer: number;
    function start() {
      clearTimeout(timer);
      setReady(false);
      if (document.visibilityState === "visible" && document.hasFocus())
        timer = window.setTimeout(() => setReady(true), LONGER_THAN_A_DOUBLE_CLICK);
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

function whereItLeads(address: string) {
  const url = URL.parse(address);
  const isWebsite = url?.protocol === "http:" || url?.protocol === "https:";
  if (!isWebsite) return address;
  return /^(localhost|127\.[\d.]+|\[::1\])$/.test(url.hostname) ? `An app on this computer (${url.host})` : url.host;
}

import { useQuery } from "@tanstack/react-query";
import { createRoute, Link, Navigate, useLocation, useNavigate } from "@tanstack/react-router";
import { type ReactNode, useEffect, useState } from "react";
import { api } from "../api";
import type { Finished } from "../api.gen";
import { Button, LOOKS_LIKE_A_BUTTON } from "../components/button";
import { InNoProfile, Problem, Warning } from "../components/problem";
import { OpenAgain } from "../home/open-again";
import { profilesQuery } from "../home/profiles";
import { useSend } from "../send";
import { rootRoute } from "./root";

export const signedInRoute = createRoute({ getParentRoute: () => rootRoute, path: "/signed-in", component: SignedIn });

function SignedIn() {
  const address = useLocation({ select: ({ searchStr }) => searchStr.slice(1) });
  const [query] = useState(address);
  const navigate = useNavigate();
  useEffect(() => {
    if (address) void navigate({ to: "/signed-in", search: {}, replace: true });
  }, [address, navigate]);
  const { data, error } = useQuery({
    queryKey: ["signed-in", query],
    queryFn: () => api("POST /api/sign-ins/finish", { body: { query } }),
    enabled: query !== "",
    staleTime: "static",
  });

  if (data && !data.keep) return <Navigate to="/logins" replace />;
  return (
    <section className="mx-auto max-w-md panel p-4 wrap-anywhere sm:mt-[12vh]">
      {data?.keep ? (
        <Keep {...data} keep={data.keep} />
      ) : (
        <div className="grid gap-4">
          {query === "" && <p>There's no sign-in to finish here. Start it again from the login.</p>}
          {query !== "" && !error && <output>Finishing the sign-in…</output>}
          <Problem error={error} />
          {(query === "" || error) && (
            <Link to="/logins" className={`${LOOKS_LIKE_A_BUTTON} justify-self-end`}>
              Go to the logins
            </Link>
          )}
        </div>
      )}
    </section>
  );
}

function Keep({ name, is_new, account, before, others, tools, profiles, keep }: Finished & { keep: string }) {
  const navigate = useNavigate();
  const { data: all = [] } = useQuery(profilesQuery);
  const chosen = all.filter(({ id }) => profiles.includes(id));
  const { send, isPending, error } = useSend(
    () => api("POST /api/sign-ins/{id}/keep", { path: { id: keep } }),
    () => navigate({ to: "/logins", replace: true }),
  );

  return (
    <div className="grid gap-4">
      <h2 className="text-lg leading-6">{is_new ? `Keep ${name}?` : `Keep this sign-in for ${name}?`}</h2>
      <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 border-y border-border py-3 [&_dt]:text-muted-foreground">
        <dt>Account</dt>
        <dd className="grid gap-1">
          {account ? <bdi>{account}</bdi> : <Warning>Account not confirmed</Warning>}
          <Doubt {...{ name, is_new, account, before, others }} />
        </dd>
        <dt>Tools</dt>
        <dd>{tools ? (is_new ? `${tools.length}, switched on from the start` : tools.length) : "Not known yet"}</dd>
        {is_new && (
          <>
            <dt>Profiles</dt>
            <dd>
              {profiles.length === 0 ? <InNoProfile /> : <p>{chosen.map(({ name }) => name).join(", ")}</p>}
              <OpenAgain profiles={chosen} />
            </dd>
          </>
        )}
      </dl>
      <Problem error={error} />
      <div className="flex justify-end gap-2">
        <Link to="/logins" replace className={LOOKS_LIKE_A_BUTTON}>
          Cancel
        </Link>
        <Button disabled={isPending} onClick={() => send()}>
          Keep
        </Button>
      </div>
    </div>
  );
}

type InDoubt = Pick<Finished, "name" | "is_new" | "account" | "before" | "others">;

function Doubt({ name, is_new, account, before, others }: InDoubt) {
  const doubts: ReactNode[] = [];
  if (before)
    doubts.push(
      <>
        Until now <b>{name}</b> was for <bdi>{before}</bdi>. The server names its accounts differently now, so the proxy
        can't tell if this is the same one. Keep it only if it is.
      </>,
    );
  else if (!is_new)
    doubts.push(
      <>
        {account ? "Until now it wasn't known" : "The server doesn't say"} whose account this is. Keep it only if it's
        the one that <b>{name}</b> is for.
      </>,
    );
  else if (!account) doubts.push("The server doesn't say whose account this is.");
  if (others.length > 0)
    doubts.push(
      <>
        Make sure it isn't the account of <Names names={others} />, which you already have on this server.
      </>,
    );
  return doubts.map((doubt, i) => <p key={i}>{doubt}</p>);
}

const LIST = new Intl.ListFormat("en-GB", { type: "disjunction" });

const Names = ({ names }: { names: string[] }) =>
  LIST.formatToParts(names).map(({ type, value }, i) => (type === "element" ? <b key={i}>{value}</b> : value));

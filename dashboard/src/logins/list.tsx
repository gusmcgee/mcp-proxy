import { Link } from "@tanstack/react-router";
import { Fragment, useState } from "react";
import type * as Api from "../api.gen";
import { Button } from "../components/button";
import { Problem, Warning } from "../components/problem";
import { columnsFor, inOrderByServer, type Login, PROBLEMS, shortAddress } from "../home/logins";
import { useSend } from "../send";
import { ACCESS, Actions, type Question, signInAgain } from "./actions";

const ROW = "mx-px border-b border-border px-3 lg:col-span-full lg:grid-cols-subgrid lg:gap-x-6 xl:gap-x-10";

export function List({ logins, profiles }: { logins: Login[]; profiles: Api.Profile[] }) {
  const columns = { ...columnsFor(logins), note: logins.some(({ note }) => note) };
  const heads = [
    ["Name", "fit-content(170px)"],
    ["Server", "fit-content(250px)"],
    ...(columns.account ? [["Account", "fit-content(250px)"]] : []),
    ...(columns.note ? [["Note to apps", "fit-content(420px)"]] : []),
    ...(columns.problem ? [["Problem", "max-content"]] : []),
    ["Profiles", "minmax(120px,1fr)"],
    ["", "22px"],
  ];
  return (
    <div
      className="lg:grid lg:gap-x-6 xl:gap-x-10"
      style={{ gridTemplateColumns: heads.map(([, width]) => width).join(" ") }}
    >
      <div className={`${ROW} leading-7 text-muted-foreground max-lg:hidden lg:grid`}>
        {heads.map(([head]) => (
          <span key={head}>{head}</span>
        ))}
      </div>
      {inOrderByServer(logins)
        .flat()
        .map((login) => (
          <Row
            key={login.id}
            login={login}
            columns={columns}
            profiles={profiles.filter(({ logins }) => logins.some((one) => one.login === login.id))}
          />
        ))}
    </div>
  );
}

function Row({
  login,
  columns,
  profiles,
}: {
  login: Login;
  columns: { account: boolean; note: boolean; problem: boolean };
  profiles: Api.Profile[];
}) {
  const { id, name, server, account, kind, own_client, note, problem } = login;
  const [asking, setAsking] = useState<Question>();
  const again = useSend(
    () => signInAgain(id, {}),
    ({ go }) => location.assign(go),
  );
  const signsIn = kind === "sign_in";
  const isSolvedByAccess = signsIn ? problem === "client_id" && own_client : problem === "sign_in";
  const isSolvedBySignIn = signsIn && !isSolvedByAccess && (problem === "sign_in" || problem === "client_id");
  return (
    <section
      aria-label={name}
      className={`grid grid-cols-[fit-content(50%)_minmax(0,1fr)_fit-content(50%)_auto] items-baseline gap-x-3 py-1.5 wrap-anywhere ${ROW}`}
    >
      <h3>{name}</h3>
      <div className="flex flex-wrap items-baseline gap-x-3 max-lg:col-span-2 max-lg:row-start-2 lg:contents">
        <p className="font-mono text-xs leading-4.5 text-muted-foreground">{shortAddress(server)}</p>
        {columns.account && (
          <p className={`max-lg:order-first ${account ? "" : "text-muted-foreground"}`}>{account ?? "Not known"}</p>
        )}
      </div>
      {columns.note && (
        <p className="text-muted-foreground empty:max-lg:hidden max-lg:col-span-3 max-lg:row-start-3">{note}</p>
      )}
      {columns.problem && (
        <p className="-my-px flex items-baseline gap-3 max-lg:col-span-2 max-lg:col-start-2 max-lg:row-start-1 max-lg:justify-self-end">
          {problem && <Warning>{PROBLEMS[problem]}</Warning>}
          {isSolvedByAccess && (
            <Button small className="max-lg:mb-1" onClick={() => setAsking("access")}>
              {ACCESS[kind].action}
            </Button>
          )}
          {isSolvedBySignIn && (
            <Button small className="max-lg:mb-1" disabled={again.isPending} onClick={() => again.send()}>
              Sign in again
            </Button>
          )}
        </p>
      )}
      <p className="max-lg:col-start-3 max-lg:row-start-2 max-lg:text-right">
        {profiles.length === 0 && <span className="text-muted-foreground">No profiles</span>}
        {profiles.map(({ id, name }, i) => (
          <Fragment key={id}>
            {i > 0 && ", "}
            <Link to="/profiles/$profile" params={{ profile: id }} className="hover:underline">
              {name}
            </Link>
          </Fragment>
        ))}
      </p>
      <div className="relative -my-px self-center justify-self-end lg:self-start max-lg:col-start-4 max-lg:row-span-2 max-lg:row-start-1">
        <Actions {...{ login, profiles, asking }} onAsk={setAsking} onSignIn={() => again.send()} />
      </div>
      <div className="col-span-full empty:hidden">
        <Problem error={again.error} />
      </div>
    </section>
  );
}

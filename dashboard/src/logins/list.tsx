import { Link } from "@tanstack/react-router";
import { Fragment } from "react";
import type * as Api from "../api.gen";
import { Warning } from "../components/problem";
import { columnsFor, inOrderByServer, type Login, PROBLEMS, shortAddress } from "../home/logins";

const ROW = "mx-px border-b border-border px-3 lg:col-span-full lg:grid-cols-subgrid lg:gap-x-4";

export function List({ logins, profiles }: { logins: Login[]; profiles: Api.Profile[] }) {
  const columns = columnsFor(logins);
  const heads = [
    ["Name", "minmax(0,200px)"],
    ["Server", "minmax(0,280px)"],
    ...(columns.account ? [["Account", "minmax(0,280px)"]] : []),
    ...(columns.problem ? [["Problem", "150px"]] : []),
    ["Profiles", "minmax(180px,1fr)"],
  ];
  return (
    <div className="lg:grid lg:gap-x-4" style={{ gridTemplateColumns: heads.map(([, width]) => width).join(" ") }}>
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
  login: { name, server, account, problem },
  columns,
  profiles,
}: {
  login: Login;
  columns: { account: boolean; problem: boolean };
  profiles: Api.Profile[];
}) {
  return (
    <section
      aria-label={name}
      className={`grid grid-cols-[minmax(0,1fr)_fit-content(60%)] items-baseline gap-x-3 py-1.5 wrap-anywhere ${ROW}`}
    >
      <h3>{name}</h3>
      <p
        className={`font-mono text-xs leading-4.5 text-muted-foreground max-lg:row-start-2 ${account ? "max-lg:hidden" : ""}`}
      >
        {shortAddress(server)}
      </p>
      {columns.account && (
        <p className={account ? "max-lg:row-start-2" : "text-muted-foreground max-lg:hidden"}>
          {account ?? "Not known"}
        </p>
      )}
      {columns.problem && (
        <p className="max-lg:col-start-2 max-lg:row-start-1">{problem && <Warning>{PROBLEMS[problem]}</Warning>}</p>
      )}
      <p className="max-lg:col-start-2 max-lg:row-start-2 max-lg:text-right">
        {profiles.length === 0 && <span className="text-muted-foreground">None</span>}
        {profiles.map(({ id, name }, i) => (
          <Fragment key={id}>
            {i > 0 && ", "}
            <Link to="/profiles/$profile" params={{ profile: id }} className="hover:underline">
              {name}
            </Link>
          </Fragment>
        ))}
      </p>
    </section>
  );
}

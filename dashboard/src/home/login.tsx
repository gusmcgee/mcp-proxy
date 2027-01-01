import { useState } from "react";
import { Dialog } from "../components/dialog";
import { Menu, MenuItem } from "../components/menu";
import { Warning } from "../components/problem";
import { EFFECTS, type LoginHere, PROBLEMS, putLogins, shortAddress } from "./logins";
import type * as Api from "../api.gen";

const ROW = "lg:col-span-full lg:grid-cols-subgrid lg:gap-x-4";

export function LoginRow({
  login,
  profile,
  columns,
}: {
  login: LoginHere;
  profile: Api.Profile;
  columns: { account: boolean; problem: boolean };
}) {
  const { id, name, server, account, problem, tools, on } = login;
  const [leaving, setLeaving] = useState(false);
  const counts = EFFECTS.map(({ effect, title }) => {
    const names = tools.filter((tool) => tool.effect === effect).map((tool) => tool.name);
    return { title, all: names.length, on: names.filter((name) => on.includes(name)).length };
  });
  const summary = counts.filter(({ on }) => on > 0).map(({ on, title }) => `${on} ${title}`);

  return (
    <li className={`relative grid grid-cols-[minmax(0,1fr)_auto_auto] items-baseline gap-x-3 py-1.5 pr-9 pl-3 ${ROW}`}>
      <p className="font-semibold wrap-anywhere">{name}</p>
      <p
        className={`font-mono text-xs leading-4.5 wrap-anywhere text-muted-foreground max-lg:row-start-2 ${columns.account ? "max-lg:hidden" : ""}`}
      >
        {shortAddress(server)}
      </p>
      {columns.account && (
        <p className={`wrap-anywhere max-lg:row-start-2 ${account ? "" : "text-muted-foreground"}`}>
          {account ?? "Not known"}
        </p>
      )}
      {columns.problem && (
        <p className="max-lg:col-start-2 max-lg:row-start-1">{problem && <Warning>{PROBLEMS[problem]}</Warning>}</p>
      )}
      {tools.length > 0 ? (
        counts.map(({ title, all, on }) => (
          <p key={title} className="text-muted-foreground max-lg:hidden">
            {all > 0 && (
              <>
                <span className={on > 0 ? "font-semibold text-foreground" : ""}>{on}</span> of {all}
              </>
            )}
          </p>
        ))
      ) : (
        <p className="col-span-3 text-muted-foreground max-lg:hidden">No tools yet</p>
      )}
      <p className="text-right text-muted-foreground max-lg:col-start-2 max-lg:row-start-2 lg:hidden">
        {tools.length > 0 ? summary.join(", ") || "No tools on" : "No tools yet"}
      </p>
      <div className="relative -my-px self-center justify-self-end max-lg:col-start-3 max-lg:row-span-2 max-lg:row-start-1">
        <Menu label={`More for ${name}`}>
          <MenuItem onPick={() => setLeaving(true)}>Take out of this profile</MenuItem>
        </Menu>
      </div>
      <Dialog
        open={leaving}
        title={`Take ${name} out of ${profile.name}?`}
        action="Take out"
        change={() =>
          putLogins(
            profile.id,
            profile.logins.filter(({ login }) => login !== id).map(({ login }) => login),
          )
        }
        onClose={() => setLeaving(false)}
      >
        <p className="text-pretty">Apps here lose its tools. If you add it again, only its Read tools are on.</p>
      </Dialog>
    </li>
  );
}

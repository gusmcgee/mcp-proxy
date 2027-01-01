import { Link } from "@tanstack/react-router";
import { Fragment, useState } from "react";
import { Dialog } from "../components/dialog";
import { Menu, MenuItem } from "../components/menu";
import { Problem, Warning } from "../components/problem";
import { useSend } from "../send";
import { EFFECTS, type LoginHere, PROBLEMS, putLogins, putSwitches, shortAddress } from "./logins";
import type * as Api from "../api.gen";

const ROW = "lg:col-span-full lg:grid-cols-subgrid lg:gap-x-4";

export function LoginRow({
  login,
  profile,
  open,
  onOpen,
  columns,
}: {
  login: LoginHere;
  profile: Api.Profile;
  open: boolean;
  onOpen: () => void;
  columns: { account: boolean; problem: boolean };
}) {
  const { id, name, server, account, problem, tools, on } = login;
  const [leaving, setLeaving] = useState(false);
  const { send, error } = useSend((switches: Partial<Api.Switches>) => putSwitches(profile.id, id, switches));
  const counts = EFFECTS.map(({ effect, title }) => {
    const names = tools.filter((tool) => tool.effect === effect).map((tool) => tool.name);
    const isOn = (name: string) => on.includes(name);
    return { title, names, on: names.filter(isOn), off: names.filter((name) => !isOn(name)) };
  });
  const summary = counts
    .filter(({ on }) => on.length > 0)
    .map(({ on, title }) => `${on.length} ${title.split(" ", 1)[0]}`);

  return (
    <li className={`relative grid grid-cols-[minmax(0,1fr)_auto_auto] items-baseline gap-x-3 py-1.5 pr-9 pl-3 ${ROW}`}>
      {tools.length > 0 ? (
        <button
          type="button"
          aria-expanded={open}
          onClick={onOpen}
          className="cursor-pointer text-left font-semibold wrap-anywhere after:absolute after:inset-0"
        >
          {name}
        </button>
      ) : (
        <p className="font-semibold wrap-anywhere">{name}</p>
      )}
      <p
        className={`font-mono text-xs leading-4.5 wrap-anywhere text-muted-foreground max-lg:row-start-2 max-lg:truncate ${columns.account ? "max-lg:hidden" : ""}`}
      >
        {shortAddress(server)}
      </p>
      {columns.account && (
        <p className={`wrap-anywhere max-lg:row-start-2 ${account ? "" : "text-muted-foreground"}`}>
          {account ?? "Not known"}
        </p>
      )}
      {columns.problem && (
        <p className="max-lg:col-start-2 max-lg:row-start-1">
          {problem && (
            <Warning>
              {problem === "no_answer" ? (
                PROBLEMS[problem]
              ) : (
                <Link to="/logins" className="relative underline">
                  {PROBLEMS[problem]}
                </Link>
              )}
            </Warning>
          )}
        </p>
      )}
      {tools.length > 0 ? (
        counts.map(({ title, names, on }) => (
          <p key={title} className="text-muted-foreground max-lg:hidden">
            {names.length > 0 && (
              <>
                <span className={on.length > 0 ? "font-semibold text-foreground" : ""}>{on.length}</span> of{" "}
                {names.length}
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
          {counts.map(({ title, on, off }) => (
            <Fragment key={title}>
              {off.length > 0 && <MenuItem onPick={() => send({ on: off })}>Turn on all {title} tools</MenuItem>}
              {on.length > 0 && <MenuItem onPick={() => send({ off: on })}>Turn off all {title} tools</MenuItem>}
            </Fragment>
          ))}
          <MenuItem onPick={() => setLeaving(true)}>Take out of this profile</MenuItem>
        </Menu>
      </div>
      <div className="col-span-full empty:hidden">
        <Problem what={`${name} didn't change.`} error={error} />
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
        <p className="text-pretty">Apps here lose its tools. If you add it again, all its tools are on.</p>
      </Dialog>
    </li>
  );
}

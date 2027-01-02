import type { ReactNode } from "react";
import { Warning } from "../components/problem";
import { When } from "../components/when";
import { type Login, PROBLEMS } from "./logins";

const REFUSED = {
  sign_in: "The server refused its access.",
  key: "The server refused its key.",
  address: "The server refused its address, which may hold its key.",
  open: "The server needs a sign-in now.",
};

function why({ problem, reason, kind, server, tools_from }: Login): ReactNode {
  const ends = "The login works again when its server does.";
  const old = problem === "old_list" && tools_from && (
    <>
      , so its tools are from <When at={tools_from} />
    </>
  );
  switch (reason) {
    case "server_error":
      return `Its server answers with an error. ${ends}`;
    case "nothing_on_localhost":
      return `Nothing answers at ${new URL(server).host}. Check that the server is running, and that it listens on 127.0.0.1 and not only on [::1].`;
    case "forwarder_gone":
      return (
        <>
          The proxy's part for localhost isn't running. <code>docker compose ps --all</code> shows it.
        </>
      );
    case "sign_in_silent":
      return "The server that gives out its access doesn't answer. The login works again when it does.";
    case "invalid_certificate":
      return "The certificate of its server isn't valid, so nothing is sent to it.";
    case "bad_address":
      return "Its address can't be used here. Add the server again by another address, such as its localhost one.";
    case "bad_answers":
      return "Its server gives answers that can't be used. Check that it works.";
    case "leads_elsewhere":
      return "Its address only leads to another one. Add that one instead.";
    case "list_too_long":
      return <>Its server's list of tools is too long{old}.</>;
    case "list_needs_access":
      return <>Its server's list of tools needs more access than this login has{old}.</>;
    case "refused_list":
      return REFUSED[kind];
    case null:
      if (problem === "sign_in") return REFUSED[kind];
      if (problem === "client_id") return "The server refused its client ID or secret.";
      return `Its server doesn't answer. ${ends}`;
  }
}

export const needsAccess = ({ problem, reason }: Login) => problem === "sign_in" || reason === "list_needs_access";

export function ProblemOf({
  login,
  word = (word) => word,
  children,
}: {
  login: Login;
  word?: (word: string) => ReactNode;
  children?: ReactNode;
}) {
  return (
    login.problem && (
      <div className="col-span-full flex flex-wrap items-baseline gap-x-3 gap-y-1">
        <Warning>
          <span className="mr-1 font-semibold">{word(PROBLEMS[login.problem])}</span>{" "}
          <span className="text-foreground">{why(login)}</span>
        </Warning>
        {children}
      </div>
    )
  );
}

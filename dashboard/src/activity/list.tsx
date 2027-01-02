import { Fragment } from "react";
import { Link } from "@tanstack/react-router";
import type { CallReason, SavedCall } from "../api.gen";
import { Warning } from "../components/problem";
import { When } from "../components/when";

const WORDS = {
  worked: "Worked",
  asked: "Asked you",
  tool_error: "Error from the tool",
  stopped: "Stopped",
  not_done: "Not done",
  not_known: "Not known",
};

const SENTENCES: Record<CallReason, string> = {
  silent: "The server said nothing for four minutes.",
  cut_off: "The connection to the server broke off before its answer came.",
  server_error: "The server answered with an error instead of a result.",
  unusable: "The server's answer couldn't be used.",
  too_large: "The server's answer was larger than 16 MB. Ask for less at once.",
  app_ended: "The proxy ended without warning before the answer came.",
  unreachable: "The server couldn't be reached.",
  refused: "The server refused this login.",
  more_access: "The login doesn't have enough access for this tool. Sign in again to ask for more.",
  cant_show: "The tool asked a question, and this app can't show any.",
  not_supported: "The tool needs something that the proxy can't pass on.",
  nobody_answered: "Nobody answered the tool's question.",
  not_allowed_anymore: "It was switched off, removed or changed before the call was sent.",
  own_problem: "The proxy had a problem of its own. Its log says more.",
};

const SOLVED_AT_THE_LOGIN: (CallReason | null)[] = ["unreachable", "refused", "more_access"];

const ROW =
  "mx-px max-lg:after:order-1 max-lg:after:w-full flex flex-wrap items-baseline gap-x-2.5 border-b border-border px-3 text-left lg:col-span-full lg:grid lg:grid-cols-subgrid lg:gap-x-6 xl:gap-x-10";
const DETAIL = "max-lg:order-3 max-lg:text-muted-foreground";
const COLUMNS = [
  ["Time", "minmax(100px,max-content)"],
  ["Login", "fit-content(170px)"],
  ["Tool", "fit-content(260px)"],
  ["Profile", "fit-content(170px)"],
  ["App", "fit-content(170px)"],
  ["Took", "max-content"],
  ["Result", "minmax(260px,1fr)"],
];

export const List = ({ calls }: { calls: SavedCall[] }) => (
  <table
    className="block lg:grid lg:gap-x-6 xl:gap-x-10"
    style={{ gridTemplateColumns: COLUMNS.map(([, width]) => width).join(" ") }}
  >
    <thead className="max-lg:sr-only lg:contents">
      <tr className={`${ROW} leading-7 text-muted-foreground`}>
        {COLUMNS.map(([head]) => (
          <th key={head} className={`font-normal ${head === "Took" ? "lg:text-right" : ""}`}>
            {head}
          </th>
        ))}
      </tr>
    </thead>
    <tbody className="contents">
      {calls.map((call) => (
        <Row key={call.id} call={call} />
      ))}
    </tbody>
  </table>
);

function Row({ call }: { call: SavedCall }) {
  const { began_at, took_ms, login, login_id, tool, profile, app, outcome, reason } = call;
  const hasProblem = outcome === "not_done" || outcome === "not_known";
  const serverWasUnusable = outcome === "not_done" && reason === "unusable";
  const isAboutTheLogin = serverWasUnusable || SOLVED_AT_THE_LOGIN.includes(reason);
  const sentence = serverWasUnusable ? "The server couldn't be used." : reason && SENTENCES[reason];
  return (
    <tr className={`py-1.5 wrap-anywhere ${ROW}`}>
      <td className="text-muted-foreground max-lg:order-1 max-lg:ml-auto">
        <When at={began_at} withTime />
      </td>
      <td className="font-semibold">
        {isAboutTheLogin && login_id !== null ? (
          <Link to="/logins" hash={`login-${login_id}`} className="underline">
            {breakable(login)}
          </Link>
        ) : (
          breakable(login)
        )}
      </td>
      <td className="font-mono text-xs leading-4.5">{breakable(tool)}</td>
      <td className={DETAIL}>{profile}</td>
      <td className={DETAIL}>{app}</td>
      <td className={`text-muted-foreground lg:text-right ${DETAIL}`}>{took_ms !== null && duration(took_ms)}</td>
      <td className={`max-lg:order-2 ${hasProblem ? "max-lg:w-full" : "text-muted-foreground max-lg:min-w-28"}`}>
        {hasProblem ? (
          <Warning>
            <span className="mr-1 font-semibold">{WORDS[outcome]}</span>{" "}
            <span className="text-foreground">{sentence}</span>
          </Warning>
        ) : (
          WORDS[outcome]
        )}
      </td>
    </tr>
  );
}

function duration(ms: number) {
  if (ms < 1000) return `${ms} ms`;
  const seconds = Math.round(ms / 1000);
  if (ms < 9_950) return `${(ms / 1000).toFixed(1)} s`;
  const [minutes, rest] = [Math.floor(seconds / 60), seconds % 60];
  return [minutes && `${minutes} min`, rest && `${rest} s`].filter(Boolean).join(" ");
}

const breakable = (name: string) =>
  name.split(/(?<=_)/).map((part, i) => (
    <Fragment key={i}>
      {i > 0 && <wbr />}
      {part}
    </Fragment>
  ));

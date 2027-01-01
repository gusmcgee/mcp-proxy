import { useLayoutEffect, useRef, useState } from "react";
import type * as Api from "../api.gen";
import { Switch } from "../components/switch";
import { EFFECTS, type LoginHere, putSwitches } from "./logins";

type Row = Api.Tool & { logins: LoginHere[] };

export function Tools({ profile, logins }: { profile: string; logins: LoginHere[] }) {
  const { box, fit } = useColumnsThatFit();
  const rows = rowsOf(logins);
  const groups = EFFECTS.map(({ effect, title }) => ({ title, rows: rows.filter((row) => row.effect === effect) }));
  const shown = groups.filter(({ rows }) => rows.length > 0);
  const bands = fit < shown.length ? shown.map((group) => [group]) : [shown];
  return (
    <div ref={box} className="grid gap-y-2 border-t border-border py-2">
      {bands.map((band) => {
        const columns = intoColumns(band, fit);
        return (
          <div
            key={band[0]!.title}
            className="grid"
            style={{ gridTemplateColumns: `repeat(${columns.length}, minmax(0, 1fr))` }}
          >
            {columns.map(({ title, rows, startsAt }, i) => (
              <Column
                key={`${title} ${startsAt}`}
                title={title}
                rows={rows}
                first={startsAt === 0}
                line={startsAt === 0 && i > 0}
                wrap={fit === 1}
                profile={profile}
                logins={logins}
              />
            ))}
          </div>
        );
      })}
    </div>
  );
}

function Column({
  title,
  rows,
  first,
  line,
  wrap,
  profile,
  logins,
}: {
  title: string;
  rows: Row[];
  first: boolean;
  line: boolean;
  wrap: boolean;
  profile: string;
  logins: LoginHere[];
}) {
  const names = withoutTheSameStart(logins.map(({ name }) => name));
  const apart = names.slice(1).map((name) => `minmax(40px, max(48px, ${name.length}ch + 12px))`);
  return (
    <div
      data-column
      className={`grid content-start px-3 ${line ? "border-l border-border" : ""} ${wrap ? "wrap-anywhere" : "whitespace-nowrap"}`}
      style={{ gridTemplateColumns: `minmax(auto, max-content) ${apart.join(" ")} minmax(${wrap ? "50%" : 0}, 1fr)` }}
    >
      <div className="col-span-full grid min-h-6 grid-cols-subgrid items-center">
        {logins.length > 1 &&
          names.map((name) => (
            <span key={name} className="justify-self-end text-right text-hint text-muted-foreground">
              {name}
            </span>
          ))}
        <span
          data-whole
          className={`justify-self-start ${logins.length > 1 ? "ml-2.5" : "col-span-full"} ${first ? "font-semibold" : "text-muted-foreground"}`}
        >
          {title}
        </span>
      </div>
      <ul aria-label={title} className="col-span-full grid grid-cols-subgrid">
        {rows.map((row) => (
          <li
            key={row.name}
            className="col-span-full grid min-h-6 grid-cols-subgrid items-center pointer-coarse:min-h-10"
          >
            {logins.map((login) =>
              row.logins.includes(login) ? (
                <Switch
                  key={login.id}
                  label={`${login.name}__${row.name}`}
                  on={login.on.includes(row.name)}
                  change={(on) => putSwitches(profile, login.id, on ? { on: [row.name] } : { off: [row.name] })}
                  withoutEffect={!!login.problem}
                />
              ) : (
                <span key={login.id} />
              ),
            )}
            <span
              data-whole
              title={row.description || undefined}
              className="ml-2.5 justify-self-start font-mono text-xs"
            >
              {row.name}
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}

function rowsOf(logins: LoginHere[]) {
  const rows = new Map<string, Row>();
  for (const login of logins) {
    for (const tool of login.tools) {
      const key = `${tool.effect} ${tool.name}`;
      const row = rows.get(key);
      if (row) row.logins.push(login);
      else rows.set(key, { ...tool, logins: [login] });
    }
  }
  return [...rows.values()].toSorted((a, b) => (a.name < b.name ? -1 : 1));
}

function withoutTheSameStart(names: string[]) {
  const first = names[0]!;
  let length = 0;
  for (let i = first.indexOf("_"); i > 0; i = first.indexOf("_", i + 1)) {
    if (names.every((name) => name.startsWith(first.slice(0, i + 1)))) length = i;
  }
  return names.map((name) => name.slice(length));
}

function intoColumns(groups: { title: string; rows: Row[] }[], fit: number) {
  const columns = (height: number) => groups.map(({ rows }) => Math.ceil(rows.length / height));
  let height = 1;
  while (columns(height).reduce((sum, count) => sum + count) > fit) height++;
  return groups.flatMap(({ title, rows }, i) => {
    const count = columns(height)[i]!;
    const each = Math.ceil(rows.length / count);
    return Array.from({ length: count }, (_, j) => ({
      title,
      startsAt: j * each,
      rows: rows.slice(j * each, (j + 1) * each),
    }));
  });
}

const PADDING_AND_LINE = 25;
const TIMES_AS_FAR_FROM_OTHER_NAMES = 1.3;

function useColumnsThatFit() {
  const box = useRef<HTMLDivElement>(null);
  const [fit, setFit] = useState(1);
  useLayoutEffect(() => {
    const names = [...box.current!.querySelectorAll("[data-whole]")];
    const measure = () => {
      const fromSwitches = [...box.current!.querySelectorAll("li")].map(
        (row) =>
          row.lastElementChild!.getBoundingClientRect().left -
          row.querySelector("[role=switch]")!.getBoundingClientRect().right,
      );
      const untilNextSwitch = Math.max(PADDING_AND_LINE, TIMES_AS_FAR_FROM_OTHER_NAMES * Math.max(...fromSwitches));
      const widths = names.map((name) => {
        const { left } = name.closest("[data-column]")!.firstElementChild!.getBoundingClientRect();
        const isTool = name.closest("li");
        return name.getBoundingClientRect().right - left + (isTool ? untilNextSwitch : PADDING_AND_LINE);
      });
      setFit(Math.max(1, Math.floor(box.current!.clientWidth / Math.max(...widths))));
    };
    const observer = new ResizeObserver(measure);
    for (const element of [box.current!, ...names]) observer.observe(element);
    measure();
    return () => observer.disconnect();
  });
  return { box, fit };
}

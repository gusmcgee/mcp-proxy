import { type ReactNode, useId, useState } from "react";
import type * as Api from "../api.gen";
import { Checkbox } from "../components/checkbox";
import { Dialog } from "../components/dialog";
import { Warning } from "../components/problem";
import { OpenAgain } from "./open-again";
import { anyAccount, inOrderByServer, type Login, PROBLEMS, putLogins, shortAddress } from "./logins";

export function PickLogins({
  logins,
  picked,
  onPicked,
}: {
  logins: Login[];
  picked: number[];
  onPicked: (picked: number[]) => void;
}) {
  const id = useId();
  const columns = { account: anyAccount(logins), problem: logins.some(({ problem }) => problem) };
  const widths = ["2fr", "3fr", ...(columns.account ? ["3fr"] : []), ...(columns.problem ? ["130px"] : [])];
  return inOrderByServer(logins)
    .flat()
    .map((login) => (
      <Checkbox
        key={login.id}
        aria-label={login.name}
        aria-describedby={`${id}-${login.id}`}
        checked={picked.includes(login.id)}
        onValue={(yes) => onPicked(yes ? [...picked, login.id] : picked.filter((one) => one !== login.id))}
      >
        <span
          className="grid grow items-baseline gap-x-3 wrap-anywhere py-1 max-sm:grid-cols-[minmax(0,1fr)_auto]!"
          style={{ gridTemplateColumns: widths.map((width) => `minmax(0, ${width})`).join(" ") }}
        >
          <span>{login.name}</span>
          <span id={`${id}-${login.id}`} className="contents text-muted-foreground">
            <span
              className={`font-mono text-xs leading-4.5 max-sm:row-start-2 ${columns.account ? "max-sm:hidden" : ""}`}
            >
              {shortAddress(login.server)}
            </span>
            {columns.account && <span className="max-sm:row-start-2">{login.account ?? "Not known"}</span>}
            {login.problem && <Warning>{PROBLEMS[login.problem]}</Warning>}
          </span>
        </span>
      </Checkbox>
    ));
}

export function AddLogins({
  profile,
  logins,
  opener,
}: {
  profile: Api.Profile;
  logins: Login[];
  opener: (open: () => void) => ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const [picked, setPicked] = useState<number[]>([]);
  const here = profile.logins.map(({ login }) => login);
  const others = logins.filter(({ id }) => !here.includes(id));
  const count = picked.length;

  function start() {
    setPicked([]);
    setOpen(true);
  }

  return (
    <>
      {others.length > 0 && opener(start)}
      <Dialog
        open={open}
        title="Add logins"
        wide
        action={count === 0 ? "Add logins" : `Add ${count} ${count === 1 ? "login" : "logins"}`}
        ready={count > 0}
        change={() => putLogins(profile.id, [...here, ...picked])}
        onClose={() => setOpen(false)}
      >
        <div>
          <PickLogins logins={others} picked={picked} onPicked={setPicked} />
        </div>
        <OpenAgain profiles={[profile]} />
      </Dialog>
    </>
  );
}

import { useNavigate } from "@tanstack/react-router";
import { type FormEvent, type ReactNode, useEffect, useRef, useState } from "react";
import { api } from "../api";
import { Button } from "../components/button";
import { Dialog } from "../components/dialog";
import { Field } from "../components/field";
import { Problem } from "../components/problem";
import { useSend } from "../send";
import { type Login, reload } from "./logins";
import { PickLogins } from "./pick-logins";

function useMakeProfile() {
  const navigate = useNavigate();
  return async ({ name, logins = [] }: { name: string; logins?: number[] }) => {
    const { id } = await api("POST /api/profiles", { body: { name, logins } });
    await reload();
    await navigate({ to: "/profiles/$profile", params: { profile: id } });
  };
}

export function NewProfile({ logins }: { logins: Login[] }) {
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const [picked, setPicked] = useState<number[]>([]);
  const makeProfile = useMakeProfile();

  function start() {
    setName("");
    setPicked([]);
    setOpen(true);
  }

  return (
    <>
      <Button variant="quiet" onClick={start}>
        <span aria-hidden="true" className="mr-1">
          +
        </span>
        New profile
      </Button>
      <Dialog
        open={open}
        title="New profile"
        wide={logins.length > 0}
        action="Make profile"
        change={() => makeProfile({ name, logins: picked })}
        onClose={() => setOpen(false)}
      >
        <Field label="Profile name" value={name} onValue={setName} autoComplete="off" required />
        {logins.length > 0 && (
          <fieldset>
            <legend className="mb-1 text-muted-foreground">Logins</legend>
            <PickLogins logins={logins} picked={picked} onPicked={setPicked} />
          </fieldset>
        )}
      </Dialog>
    </>
  );
}

export function FirstSteps() {
  const [name, setName] = useState("general");
  const { send, isPending, error } = useSend(useMakeProfile());
  const form = useRef<HTMLFormElement>(null);
  useEffect(() => form.current?.querySelector("input")?.focus(), []);

  function submit(event: FormEvent) {
    event.preventDefault();
    send({ name });
  }

  return (
    <div className="mx-auto mt-[12vh] max-w-160">
      <h2 className="mb-3 pl-4 text-lg leading-6">Set up MCP Trunk</h2>
      <ol className="panel divide-y divide-border">
        <Step number={1} title="Make profile" now>
          <p className="text-muted-foreground">A profile decides which servers an app gets.</p>
          <form ref={form} onSubmit={submit} className="mt-2 grid grid-cols-[minmax(0,1fr)_auto] items-end gap-2">
            <Field
              label="Profile name"
              value={name}
              onValue={setName}
              readOnly={isPending}
              autoComplete="off"
              required
            />
            <Button type="submit" disabled={isPending}>
              Make profile
            </Button>
          </form>
          <div className="mt-2 empty:hidden">
            <Problem error={error} />
          </div>
        </Step>
        <Step number={2} title="Add server">
          <p className="text-muted-foreground">Paste an MCP server's URL.</p>
        </Step>
        <Step number={3} title="Connect app">
          <p className="text-muted-foreground">
            Give the profile's URL to an app, such as Claude Code or Codex. It signs in through your browser.
          </p>
        </Step>
      </ol>
    </div>
  );
}

function Step({
  number,
  title,
  now = false,
  children,
}: {
  number: number;
  title: string;
  now?: boolean;
  children: ReactNode;
}) {
  return (
    <li className="grid grid-cols-[20px_minmax(0,1fr)] gap-x-2 px-4 py-3.5 wrap-anywhere">
      <span className={now ? "font-semibold" : "font-medium text-muted-foreground"}>{number}</span>
      <div>
        <h3 className={now ? "" : "font-medium text-muted-foreground"}>{title}</h3>
        {children}
      </div>
    </li>
  );
}

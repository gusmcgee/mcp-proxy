import { Link, useNavigate } from "@tanstack/react-router";
import { type FormEvent, type ReactNode, useEffect, useId, useRef, useState } from "react";
import { api } from "../api";
import type * as Api from "../api.gen";
import { Button, LOOKS_LIKE_A_BUTTON } from "../components/button";
import { Checkbox } from "../components/checkbox";
import { Field } from "../components/field";
import { Problem } from "../components/problem";
import { reload } from "../home/logins";
import { useSend } from "../send";
import { KeyField, UrlField } from "./fields";

const WAYS = [
  { way: "key", title: "With a key" },
  { way: "nothing", title: "Not needed" },
] as const;

const EMPTY = { way: "nothing" as Api.Checked["needs"], key: "", header: "", name: "", note: "" };

const mayHoldAKey = (url: string) => [...new URL(url).searchParams.values()].some((value) => value.length >= 16);

export function NewLogin({ profiles, from }: { profiles: Api.Profile[]; from?: string }) {
  const [url, setUrl] = useState("");
  const [checked, setChecked] = useState<Api.Checked>();
  const [typed, setTyped] = useState(EMPTY);
  const [picked, setPicked] = useState(from ? [from] : []);
  const back = from ? ({ to: "/profiles/$profile", params: { profile: from } } as const) : ({ to: "/logins" } as const);
  const navigate = useNavigate();

  const check = useSend(
    () => api("POST /api/logins/check", { body: { url } }),
    (found) => {
      setUrl(found.url);
      setChecked(found);
      setTyped({ ...typed, way: found.needs, key: "", header: "" });
    },
  );
  const add = useSend(
    async () => {
      const { way, key, header, name, note } = typed;
      const signIn = way === "key" && { key, ...(header && { key_header: header }) };
      await api("POST /api/logins", { body: { url, name, note, profiles: picked, ...signIn } });
      await reload();
    },
    () => navigate(back),
  );
  const isChecked = checked?.url === url;
  const form = useRef<HTMLFormElement>(null);
  useEffect(() => form.current?.querySelector("input")?.focus(), []);

  function submit(event: FormEvent) {
    event.preventDefault();
    if (isChecked) add.send();
    else check.send();
  }

  return (
    <div className="mx-auto mt-5 max-w-180">
      <h2 className="mb-3 pl-4 text-lg leading-6">New login</h2>
      <form ref={form} onSubmit={submit} className="panel wrap-anywhere">
        <div className="grid gap-3.5 p-4">
          <UrlField
            labelBeside
            label="Server URL"
            hint={
              isChecked &&
              mayHoldAKey(url) &&
              'If this address has a key in it, it\'s safer under "With a key" instead.'
            }
            value={url}
            onValue={setUrl}
            readOnly={check.isPending || add.isPending}
          />
          {isChecked ? (
            <Details
              {...{ checked, typed, profiles, picked }}
              onTyped={(change) => setTyped({ ...typed, ...change })}
              onPicked={setPicked}
              readOnly={add.isPending}
            />
          ) : null}
          {!isChecked && (
            <div className="-mt-2 empty:hidden sm:pl-30">
              <Problem error={check.error} />
            </div>
          )}
        </div>
        <div className="flex flex-wrap items-center justify-end gap-2 border-t border-border px-4 py-3">
          {isChecked && (
            <div className="w-full empty:hidden sm:w-auto sm:flex-1">
              <Problem error={add.error} />
            </div>
          )}
          <Link {...back} className={LOOKS_LIKE_A_BUTTON}>
            Cancel
          </Link>
          {isChecked ? (
            <Button key="add" type="submit" className="min-w-22" disabled={add.isPending}>
              {add.isPending ? "Adding…" : "Add login"}
            </Button>
          ) : (
            <Button key="check" type="submit" className="min-w-22" disabled={check.isPending}>
              {check.isPending ? "Checking…" : "Check"}
            </Button>
          )}
        </div>
      </form>
    </div>
  );
}

function Details({
  checked,
  typed,
  onTyped,
  profiles,
  picked,
  onPicked,
  readOnly,
}: {
  checked: Api.Checked;
  typed: typeof EMPTY;
  onTyped: (change: Partial<typeof EMPTY>) => void;
  profiles: Api.Profile[];
  picked: string[];
  onPicked: (picked: string[]) => void;
  readOnly: boolean;
}) {
  const id = useId();
  const { way, key, header, name, note } = typed;
  const tools = checked.tools ?? [];
  const count = tools.length > 0 && `, ${tools.filter(({ effect }) => effect === "read").length} of ${tools.length}`;
  const plain = { labelBeside: true, readOnly, autoCapitalize: "none", spellCheck: false };
  const details = useRef<HTMLDivElement>(null);
  useEffect(() => details.current?.querySelector<HTMLInputElement>("input:not([type=radio])")?.focus(), []);

  return (
    <div ref={details} className="contents">
      <Beside id={`${id}-ways`} label="Sign in">
        <div role="radiogroup" aria-labelledby={`${id}-ways`} className="flex flex-wrap gap-x-5">
          {WAYS.map((one) => (
            <label key={one.way} className="flex min-h-7 cursor-pointer items-center gap-2 pointer-coarse:min-h-10">
              <input
                type="radio"
                name={`${id}-way`}
                checked={way === one.way}
                onChange={() => onTyped({ way: one.way })}
                className="size-3.5 shrink-0 cursor-pointer appearance-none rounded-full border border-control bg-field checked:border-4 checked:border-live pointer-coarse:size-5 pointer-coarse:checked:border-6"
              />
              {one.title}
            </label>
          ))}
        </div>
      </Beside>
      {way === "key" && (
        <>
          <KeyField labelBeside label="Key" value={key} onValue={(key) => onTyped({ key })} readOnly={readOnly} />
          <Field
            {...plain}
            label="Header"
            hint={
              <>
                Only if the server's instructions name one. Otherwise the key is sent as{" "}
                <span className="font-mono text-xs">Authorization: Bearer</span>.
              </>
            }
            value={header}
            onValue={(header) => onTyped({ header })}
            autoComplete="off"
          />
        </>
      )}
      <Field
        {...plain}
        label="Name"
        hint={
          <>
            Lowercase, up to 16 characters. Its tools start with this, as in{" "}
            <span className="font-mono text-xs">{name || "mail_work"}__search</span>.{" "}
            <span className="text-foreground">It can't change later.</span>
          </>
        }
        value={name}
        onValue={(name) => onTyped({ name })}
        autoComplete="off"
        required
      />
      <Field
        labelBeside
        label="Note to apps"
        value={note}
        onValue={(note) => onTyped({ note })}
        readOnly={readOnly}
        autoComplete="off"
      />
      {profiles.length > 0 && (
        <Beside id={`${id}-profiles`} label="Profiles">
          <fieldset
            aria-labelledby={`${id}-profiles`}
            aria-describedby={`${id}-tools`}
            className="flex min-w-0 flex-wrap gap-x-5"
          >
            {profiles.map((profile) => (
              <Checkbox
                key={profile.id}
                checked={picked.includes(profile.id)}
                onValue={(yes) => onPicked(yes ? [...picked, profile.id] : picked.filter((one) => one !== profile.id))}
              >
                <span className="min-w-0">{profile.name}</span>
              </Checkbox>
            ))}
          </fieldset>
          {picked.length > 0 && (
            <p id={`${id}-tools`} className="text-hint text-muted-foreground">
              Only its Read tools will be on{count}. You turn on others on the profile's page.
            </p>
          )}
        </Beside>
      )}
    </div>
  );
}

function Beside({ id, label, children }: { id: string; label: string; children: ReactNode }) {
  return (
    <div className="grid gap-x-4 gap-y-1 sm:grid-cols-[104px_minmax(0,1fr)]">
      <span id={id} className="text-muted-foreground sm:leading-7">
        {label}
      </span>
      <div className="grid min-w-0 gap-1">{children}</div>
    </div>
  );
}

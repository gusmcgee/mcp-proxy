import { Link, useNavigate } from "@tanstack/react-router";
import { type FormEvent, useEffect, useId, useRef, useState } from "react";
import { api } from "../api";
import type * as Api from "../api.gen";
import { Beside } from "../components/beside";
import { Button, LOOKS_LIKE_A_BUTTON } from "../components/button";
import { Checkbox } from "../components/checkbox";
import { Choice } from "../components/choice";
import { Field } from "../components/field";
import { InNoProfile, Problem } from "../components/problem";
import { reload } from "../home/logins";
import { OpenAgain } from "../home/open-again";
import { useSend } from "../send";
import { HeaderField, KeyField, NoteField, UrlField } from "./fields";
import { asOwnClient, NO_CLIENT, OptionalSettings, OwnClient } from "./own-client";

const WAYS = [
  { value: "browser", title: "On the server's page", at: ["browser"] },
  { value: "own_client", title: "With your own client ID", at: ["browser", "own_client"] },
  { value: "key", title: "With a key" },
  { value: "nothing", title: "Not needed" },
] as const;

const waysFor = ({ needs }: Api.Checked) => WAYS.filter((way) => !("at" in way) || way.at.some((one) => one === needs));

const EMPTY = { ...NO_CLIENT, way: "nothing" as Api.Checked["needs"], key: "", header: "", name: "", note: "" };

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
      const { name, note } = typed;
      setTyped({ ...EMPTY, name, note, way: found.needs, from: found.reusable[0]?.login });
    },
  );
  const add = useSend(
    async () => {
      const { way, key, header, name, note, scopes, extra } = typed;
      const login = { url, name, note, profiles: picked };
      if (signsInThere) {
        const own = way === "own_client" && { own_client: asOwnClient(typed), scopes, extra };
        return (await api("POST /api/sign-ins", { body: { ...login, ...own } })).go;
      }
      const withKey = way === "key" && { key, ...(header && { key_header: header }) };
      await api("POST /api/logins", { body: { ...login, ...withKey } });
      await reload();
    },
    (go) => (go ? location.assign(go) : navigate(back)),
  );
  const signsInThere = typed.way === "browser" || typed.way === "own_client";
  const isChecked = checked?.url === url;
  const form = useRef<HTMLFormElement>(null);
  useEffect(() => form.current?.querySelector("input")?.focus(), []);

  function changeUrl(url: string) {
    setUrl(url);
    check.forget();
    add.forget();
  }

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
            onValue={changeUrl}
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
              {signsInThere ? (add.isPending ? "Opening…" : "Sign in") : add.isPending ? "Adding…" : "Add login"}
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
  const count = checked.tools?.length ?? 0;
  const plain = { labelBeside: true, readOnly, autoCapitalize: "none", spellCheck: false };
  const details = useRef<HTMLDivElement>(null);
  useEffect(() => details.current?.querySelector<HTMLInputElement>("input:not([type=radio])")?.focus(), []);

  return (
    <div ref={details} className="contents">
      <Choice label="Sign in" options={waysFor(checked)} value={way} onValue={(way) => onTyped({ way })} />
      {checked.why_no_page && way !== "nothing" && (
        <div className="-mt-2 sm:pl-30">
          <Problem error={new Error(checked.why_no_page)} />
        </div>
      )}
      {way === "own_client" && <OwnClient {...{ checked, typed, onTyped, readOnly }} />}
      {way === "key" && (
        <>
          <KeyField labelBeside label="Key" value={key} onValue={(key) => onTyped({ key })} readOnly={readOnly} />
          <HeaderField labelBeside value={header} onValue={(header) => onTyped({ header })} readOnly={readOnly} />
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
      <NoteField labelBeside value={note} onValue={(note) => onTyped({ note })} readOnly={readOnly} />
      <Beside id={`${id}-profiles`} label="Profiles">
        {profiles.length > 0 && (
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
        )}
        <div id={`${id}-tools`} className="text-hint text-muted-foreground">
          {picked.length > 0 ? (
            <p>
              {count > 1 ? `Its ${count} tools will all be on` : "All its tools will be on"}. You turn off the ones you
              don't want on the profile's page.
            </p>
          ) : (
            <InNoProfile />
          )}
          <OpenAgain profiles={profiles.filter(({ id }) => picked.includes(id))} />
        </div>
      </Beside>
      {way === "own_client" && <OptionalSettings {...{ typed, onTyped, readOnly }} />}
    </div>
  );
}

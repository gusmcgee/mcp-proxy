import { type FormEvent, useId, useState } from "react";
import { api, queryClient } from "../api";
import type { Profile } from "../api.gen";
import { BOX, Field } from "../components/field";
import { Problem } from "../components/problem";
import { Button } from "../components/button";
import { useSend } from "../send";
import { profilesQuery } from "./profiles";

export function AddServer({ profiles }: { profiles: Profile[] }) {
  const id = useId();
  const rule = useId();
  const [url, setUrl] = useState("");
  const [name, setName] = useState("");
  const [picked, setPicked] = useState("");
  // With several profiles, nothing is picked for you. A server for work could end up at home.
  const profile = picked || (profiles.length === 1 ? profiles[0]!.id : "");
  const { send, isPending, error } = useSend(async () => {
    await api("POST /api/servers", { body: { url, name, profile } });
    await queryClient.invalidateQueries(profilesQuery);
    setUrl("");
    setName("");
  });

  function submit(event: FormEvent) {
    event.preventDefault();
    send();
  }

  return (
    <form onSubmit={submit} className="panel grid content-start gap-3 p-3 sm:grid-cols-[minmax(0,2fr)_minmax(0,1fr)_minmax(0,1fr)_auto] sm:items-end">
      <Field label="Server URL" mono value={url} onValue={setUrl} readOnly={isPending} inputMode="url" autoComplete="off" autoCapitalize="none" spellCheck={false} required />
      <Field label="Name" aria-describedby={rule} value={name} onValue={setName} readOnly={isPending} autoComplete="off" autoCapitalize="none" spellCheck={false} required />
      <p id={rule} className="-mt-2 text-hint text-muted-foreground sm:col-span-3 sm:col-start-2 sm:row-start-2">
        Lowercase, up to 16 characters. It starts the names of its tools and can't change later.
      </p>
      <div className="grid gap-1">
        <label htmlFor={id} className="text-muted-foreground">
          Profile
        </label>
        <select
          id={id}
          value={profile}
          onChange={(event) => setPicked(event.target.value)}
          disabled={profiles.length === 0}
          required
          className={`${BOX} pr-2 pl-1`}
        >
          <option value="" disabled>
            {profiles.length > 0 ? "Pick one" : "None yet"}
          </option>
          {profiles.map((profile) => (
            <option key={profile.id} value={profile.id}>
              {profile.name}
            </option>
          ))}
        </select>
      </div>
      <Button type="submit" className="min-w-22" disabled={isPending || profiles.length === 0}>
        {isPending ? "Checking…" : "Add server"}
      </Button>
      <div className="wrap-anywhere empty:hidden sm:col-span-full">
        <Problem error={error} />
      </div>
    </form>
  );
}

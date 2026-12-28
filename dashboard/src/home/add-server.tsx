import { useMutation } from "@tanstack/react-query";
import { type FormEvent, useId, useState } from "react";
import { api, queryClient } from "../api";
import type { components } from "../api.gen";
import { Field } from "../components/field";
import { Problem } from "../components/problem";
import { Button } from "../components/ui/button";
import { profilesQuery } from "./profiles";

export function AddServer({ profiles }: { profiles: components["schemas"]["Profile"][] }) {
  const id = useId();
  const rule = useId();
  const [url, setUrl] = useState("");
  const [name, setName] = useState("");
  const [picked, setPicked] = useState("");
  // With several profiles, nothing is picked for you. A server for work could end up at home.
  const profile = picked || (profiles.length === 1 ? profiles[0]!.id : "");
  const add = useMutation({
    mutationFn: async () => {
      await api.POST("/api/servers", { body: { url, name, profile } });
      await queryClient.invalidateQueries(profilesQuery);
    },
    onSuccess: () => {
      setUrl("");
      setName("");
    },
  });

  function submit(event: FormEvent) {
    event.preventDefault();
    add.mutate();
  }

  return (
    <form onSubmit={submit} className="panel grid content-start gap-3 p-4 sm:grid-cols-[minmax(0,2fr)_minmax(0,1fr)_minmax(0,1fr)_auto] sm:items-end">
      <Field label="Server URL" value={url} onValue={setUrl} readOnly={add.isPending} inputMode="url" autoComplete="off" autoCapitalize="none" spellCheck={false} required />
      <Field label="Name" aria-describedby={rule} value={name} onValue={setName} readOnly={add.isPending} autoComplete="off" autoCapitalize="none" spellCheck={false} required />
      <p id={rule} className="-mt-2 text-muted-foreground sm:col-span-3 sm:col-start-2 sm:row-start-2">
        Lowercase, up to 16 characters. It starts the names of its tools and can't change later.
      </p>
      <div className="grid gap-1">
        <label htmlFor={id} className="font-medium">
          Profile
        </label>
        <select
          id={id}
          value={profile}
          onChange={(event) => setPicked(event.target.value)}
          disabled={profiles.length === 0}
          required
          className="h-8 w-full min-w-0 border border-muted-foreground bg-background px-1 pointer-coarse:text-base disabled:border-dashed"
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
      <Button type="submit" className="min-w-26" disabled={add.isPending || profiles.length === 0}>
        {add.isPending ? "Checking…" : "Add server"}
      </Button>
      <div className="wrap-anywhere empty:hidden sm:col-span-full">
        <Problem error={add.error} />
      </div>
    </form>
  );
}

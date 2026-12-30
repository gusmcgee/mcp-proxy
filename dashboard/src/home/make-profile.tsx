import { useNavigate } from "@tanstack/react-router";
import { type FormEvent, useState } from "react";
import { api, queryClient } from "../api";
import { Field } from "../components/field";
import { Problem } from "../components/problem";
import { Button } from "../components/button";
import { useSend } from "../send";
import { profilesQuery } from "./profiles";

export function MakeProfile() {
  const [name, setName] = useState("");
  const navigate = useNavigate();
  const { send, isPending, error } = useSend(async () => {
    const { id } = await api("POST /api/profiles", { body: { name } });
    await queryClient.invalidateQueries(profilesQuery);
    setName("");
    await navigate({ to: "/profiles/$profile", params: { profile: id } });
  });

  function submit(event: FormEvent) {
    event.preventDefault();
    send();
  }

  return (
    <form onSubmit={submit} className="panel grid content-start gap-3 p-3 sm:grid-cols-[minmax(0,1fr)_auto] sm:items-end">
      <Field label="Profile name" value={name} onValue={setName} readOnly={isPending} autoComplete="off" required />
      <Button type="submit" variant="outline" disabled={isPending}>
        Make profile
      </Button>
      <div className="wrap-anywhere empty:hidden sm:col-span-full">
        <Problem error={error} />
      </div>
    </form>
  );
}

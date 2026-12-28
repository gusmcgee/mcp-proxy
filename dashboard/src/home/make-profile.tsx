import { useMutation } from "@tanstack/react-query";
import { type FormEvent, useState } from "react";
import { api, queryClient } from "../api";
import { Field } from "../components/field";
import { Problem } from "../components/problem";
import { Button } from "../components/ui/button";
import { profilesQuery } from "./profiles";

export function MakeProfile() {
  const [name, setName] = useState("");
  const make = useMutation({
    mutationFn: async () => {
      await api.POST("/api/profiles", { body: { name } });
      await queryClient.invalidateQueries(profilesQuery);
    },
    onSuccess: () => setName(""),
  });

  function submit(event: FormEvent) {
    event.preventDefault();
    make.mutate();
  }

  return (
    <form onSubmit={submit} className="panel grid content-start gap-3 p-4 sm:grid-cols-[minmax(0,1fr)_auto] sm:items-end">
      <Field label="Profile name" value={name} onValue={setName} readOnly={make.isPending} autoComplete="off" required />
      <Button type="submit" variant="outline" disabled={make.isPending}>
        Make profile
      </Button>
      <div className="wrap-anywhere empty:hidden sm:col-span-full">
        <Problem error={make.error} />
      </div>
    </form>
  );
}

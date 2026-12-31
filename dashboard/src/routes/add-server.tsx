import { createRoute, Link, useNavigate } from "@tanstack/react-router";
import { type FormEvent, useEffect, useRef, useState } from "react";
import { api, queryClient } from "../api";
import type * as Api from "../api.gen";
import { Button, LOOKS_LIKE_A_BUTTON } from "../components/button";
import { Field } from "../components/field";
import { Problem } from "../components/problem";
import { profilesQuery, WithProfiles } from "../home/profiles";
import { useSend } from "../send";
import { NotFound, rootRoute } from "./root";

export const addServerRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/profiles/$profile/add-server",
  component: AddServer,
});

function AddServer() {
  const { profile: id } = addServerRoute.useParams();
  return (
    <WithProfiles>
      {(profiles) => {
        const profile = profiles.find((profile) => profile.id === id);
        return profile ? <Form profile={profile} /> : <NotFound />;
      }}
    </WithProfiles>
  );
}

function Form({ profile }: { profile: Api.Profile }) {
  const [url, setUrl] = useState("");
  const [name, setName] = useState("");
  const back = { to: "/profiles/$profile", params: { profile: profile.id } } as const;
  const navigate = useNavigate();
  const { send, isPending, error } = useSend(
    async () => {
      await api("POST /api/servers", { body: { url, name, profile: profile.id } });
      await queryClient.invalidateQueries(profilesQuery);
    },
    () => navigate(back),
  );
  const form = useRef<HTMLFormElement>(null);
  useEffect(() => form.current?.querySelector("input")?.focus(), []);

  function submit(event: FormEvent) {
    event.preventDefault();
    send();
  }

  return (
    <div className="mx-auto mt-5 max-w-180">
      <h2 className="mb-3 pl-4 text-lg leading-6">Add server</h2>
      <form ref={form} onSubmit={submit} className="panel">
        <div className="grid gap-3.5 p-4">
          <Field
            labelBeside
            label="Server URL"
            mono
            value={url}
            onValue={setUrl}
            readOnly={isPending}
            inputMode="url"
            autoComplete="off"
            autoCapitalize="none"
            spellCheck={false}
            required
          />
          <Field
            labelBeside
            label="Name"
            hint={
              <>
                Lowercase, up to 16 characters. Its tools start with this, as in{" "}
                <span className="font-mono text-xs">{name || "mail_work"}__search</span>.{" "}
                <span className="text-foreground">It can't change later.</span>
              </>
            }
            value={name}
            onValue={setName}
            readOnly={isPending}
            autoComplete="off"
            autoCapitalize="none"
            spellCheck={false}
            required
          />
          <div className="grid gap-x-4 gap-y-1 wrap-anywhere sm:grid-cols-[104px_minmax(0,1fr)]">
            <span className="text-muted-foreground">Profile</span>
            <span>{profile.name}</span>
          </div>
          <div className="wrap-anywhere empty:hidden sm:pl-30">
            <Problem error={error} />
          </div>
        </div>
        <div className="flex justify-end gap-2 border-t border-border px-4 py-3">
          <Link {...back} className={LOOKS_LIKE_A_BUTTON}>
            Cancel
          </Link>
          <Button type="submit" className="min-w-22" disabled={isPending}>
            {isPending ? "Checking…" : "Add server"}
          </Button>
        </div>
      </form>
    </div>
  );
}

import { type FormEvent, useEffect, useRef, useState } from "react";
import { api, forgetSecret, keepSecret, queryClient, stateQuery } from "./api";
import { Field } from "./components/field";
import { Problem } from "./components/problem";
import { Button } from "./components/button";
import { useSend } from "./send";

export function SignIn({ firstVisit }: { firstVisit: boolean }) {
  const form = useRef<HTMLFormElement>(null);
  const [code, setCode] = useState("");
  const [password, setPassword] = useState("");
  const { send, isPending, error } = useSend(async () => {
    const { secret } = firstVisit
      ? await api("POST /api/password", { body: { code: code.trim(), password } })
      : await api("POST /api/session", { body: { password } });
    keepSecret(secret);
    await queryClient.fetchQuery(stateQuery);
  });

  useEffect(() => form.current?.querySelector("input")?.focus(), []);

  function submit(event: FormEvent) {
    event.preventDefault();
    send();
  }

  return (
    <form ref={form} onSubmit={submit} className="panel mx-auto mt-[12vh] grid max-w-sm gap-4 p-4">
      {firstVisit && (
        <>
          <p>
            The code is in the backend's log, which “docker compose logs backend” shows. After a password reset, use the
            one that the reset printed.
          </p>
          <Field
            label="One-time code"
            value={code}
            onValue={setCode}
            autoComplete="one-time-code"
            autoCapitalize="none"
            spellCheck={false}
            required
          />
        </>
      )}
      <Field
        label={firstVisit ? "New password" : "Password"}
        hint={firstVisit ? "At least 8 characters" : undefined}
        value={password}
        onValue={setPassword}
        type="password"
        autoComplete={firstVisit ? "new-password" : "current-password"}
        required
      />
      <Problem error={error} />
      <Button type="submit" disabled={isPending}>
        {firstVisit ? "Set password" : "Sign in"}
      </Button>
    </form>
  );
}

export function SignOut() {
  const { send, isPending, error } = useSend(async () => {
    await api("DELETE /api/session");
    forgetSecret();
    location.reload();
  });
  return (
    <div className="flex items-center gap-3">
      <Problem error={error} />
      <Button variant="quiet" className="-mr-2.5" disabled={isPending} onClick={() => send()}>
        Sign out
      </Button>
    </div>
  );
}

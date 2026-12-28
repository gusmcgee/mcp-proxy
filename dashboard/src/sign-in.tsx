import { queryOptions, useMutation } from "@tanstack/react-query";
import { type FormEvent, useEffect, useRef, useState } from "react";
import { api, queryClient } from "./api";
import { Field } from "./components/field";
import { Problem } from "./components/problem";
import { Button } from "./components/ui/button";

/** Whether this browser is signed in, and whether there is a password at all. */
export const stateQuery = queryOptions({
  queryKey: ["state"],
  queryFn: async () => (await api.GET("/api/state")).data!.state,
});

// Any answer can be the first to say that the session has ended.
api.use({
  async onResponse({ response }) {
    if (response.status === 401) await queryClient.invalidateQueries(stateQuery);
  },
});

/** Stands in a page's place until you're signed in. */
export function SignIn({ firstVisit }: { firstVisit: boolean }) {
  const form = useRef<HTMLFormElement>(null);
  const [code, setCode] = useState("");
  const [password, setPassword] = useState("");
  const send = useMutation({
    mutationFn: async () => {
      if (firstVisit) await api.POST("/api/password", { body: { code: code.trim(), password } });
      else await api.POST("/api/session", { body: { password } });
      await queryClient.fetchQuery(stateQuery);
    },
  });

  // Nothing else is on the page, and what had the focus before may be hidden now.
  useEffect(() => form.current?.querySelector("input")?.focus(), []);

  function submit(event: FormEvent) {
    event.preventDefault();
    send.mutate();
  }

  return (
    <form ref={form} onSubmit={submit} className="panel mx-auto mt-[12vh] grid max-w-sm gap-4 p-5">
      {firstVisit && (
        <>
          <p>
            The code is in the log. To read it, run <code className="font-mono text-[13px]">docker compose logs backend</code> where the proxy runs.
          </p>
          <Field label="One-time code" value={code} onValue={setCode} autoComplete="one-time-code" autoCapitalize="none" spellCheck={false} required />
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
      <Problem error={send.error} />
      <Button type="submit" disabled={send.isPending}>
        {firstVisit ? "Set password" : "Sign in"}
      </Button>
    </form>
  );
}

/** Ends the session, and starts the page over so that nothing of it is kept. */
export function SignOut() {
  const send = useMutation({
    mutationFn: () => api.DELETE("/api/session"),
    onSuccess: () => location.reload(),
  });
  return (
    <div className="flex items-center gap-3">
      <Problem error={send.error} />
      <Button variant="outline" disabled={send.isPending} onClick={() => send.mutate()}>
        Sign out
      </Button>
    </div>
  );
}

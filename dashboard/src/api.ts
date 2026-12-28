import { QueryClient } from "@tanstack/react-query";
import createClient from "openapi-fetch";
import type { components, paths } from "./api.gen";

/** The backend said no. The message is its sentence for the person. */
export class Refused extends Error {
  readonly status: number;

  constructor(sentence: string, status: number) {
    super(sentence);
    this.status = status;
  }
}

const NO_ANSWER = "The proxy doesn't answer. Try again in a moment.";

/** Talks to the backend. A request that fails throws, so `error` in its result is never set. */
export const api = createClient<paths>();
api.use({
  async onResponse({ response }) {
    if (response.ok) return;
    // Without a backend, the web server answers, and not in JSON.
    const answer = (await response.json().catch(() => null)) as components["schemas"]["Refusal"] | null;
    throw answer?.error ? new Refused(answer.error, response.status) : new Error(NO_ANSWER);
  },
  onError: () => new Error(NO_ANSWER),
});

export const queryClient = new QueryClient({
  // Asking again doesn't change a refusal.
  defaultOptions: { queries: { retry: (count, error) => count < 3 && !(error instanceof Refused) } },
});

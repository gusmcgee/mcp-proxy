import { QueryClient, queryOptions } from "@tanstack/react-query";
import type { Refusal, Requests } from "./api.gen";

/** The backend said no. The message is its sentence for the person. */
export class Refused extends Error {
  readonly status: number;

  constructor(sentence: string, status: number) {
    super(sentence);
    this.status = status;
  }
}

/** Where the browser keeps what signing in returned. Pages of another port can't read it. */
const SECRET = "session";

/** Keeps what signing in returned, for every page and until you sign out. Without it, the browser forgets the last one. */
export function keepSecret(secret?: string) {
  if (secret) localStorage.setItem(SECRET, secret);
  else localStorage.removeItem(SECRET);
}

/** What a request needs, and the query of the page's address where the backend wants it unchanged. */
type Sent<Request extends keyof Requests> = Omit<Requests[Request], "answer"> & { query?: string };

/** Sends a request to the backend and returns the answer. Throws a sentence for the person if it doesn't work. */
export async function api<Request extends keyof Requests>(
  request: Request,
  ...[sent]: {} extends Sent<Request> ? [Sent<Request>?] : [Sent<Request>]
): Promise<Requests[Request]["answer"]> {
  const { path = {}, query, body }: { path?: Record<string, string>; query?: string; body?: unknown } = sent ?? {};
  const [method, address] = request.split(" ") as [string, string];
  const url = address.replace(/{(\w+)}/g, (_, name: string) => encodeURIComponent(path[name]!));
  const headers: Record<string, string> = {};
  const secret = localStorage.getItem(SECRET);
  if (secret) headers.authorization = `Bearer ${secret}`;
  if (body !== undefined) headers["content-type"] = "application/json";
  let response, answer;
  try {
    response = await fetch(query ? `${url}?${query}` : url, {
      method,
      headers,
      ...(body !== undefined && { body: JSON.stringify(body) }),
    });
    const text = await response.text();
    // Without a backend, the web server answers, and not in JSON.
    answer = text ? JSON.parse(text) : undefined;
  } catch {
    throw new Error(NO_ANSWER);
  }
  if (response.ok) return answer;
  // Any answer can be the first to say that the session has ended.
  if (response.status === 401) await queryClient.invalidateQueries(stateQuery);
  const sentence = (answer as Refusal | undefined)?.error;
  throw sentence ? new Refused(sentence, response.status) : new Error(NO_ANSWER);
}

const NO_ANSWER = "The proxy doesn't answer. Try again in a moment.";

export const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      networkMode: "always",
      refetchOnReconnect: true,
      retry: (count, error) => count < 3 && !(error instanceof Refused),
    },
    mutations: { networkMode: "always" },
  },
});

/** Whether this browser is signed in, and whether there is a password at all. */
export const stateQuery = queryOptions({
  queryKey: ["state"],
  queryFn: async () => (await api("GET /api/state")).state,
});

import { QueryClient, queryOptions } from "@tanstack/react-query";
import type { Refusal, Requests } from "./api.gen";

export class Refused extends Error {
  readonly status: number;

  constructor(sentence: string, status: number) {
    super(sentence);
    this.status = status;
  }
}

const STORAGE_KEY = "session";

export function keepSecret(secret: string) {
  localStorage.setItem(STORAGE_KEY, secret);
}

export function forgetSecret() {
  localStorage.removeItem(STORAGE_KEY);
}

type Sent<Request extends keyof Requests> = Omit<Requests[Request], "answer"> & { rawQuery?: string };

export async function api<Request extends keyof Requests>(
  request: Request,
  ...[sent]: {} extends Sent<Request> ? [Sent<Request>?] : [Sent<Request>]
): Promise<Requests[Request]["answer"]> {
  const {
    path = {},
    rawQuery,
    body,
  }: { path?: Record<string, string | number>; rawQuery?: string; body?: unknown } = sent ?? {};
  const [method, address] = request.split(" ") as [string, string];
  const url = address.replace(/{(\w+)}/g, (_, name: string) => encodeURIComponent(path[name]!));
  const headers: Record<string, string> = {};
  const secret = localStorage.getItem(STORAGE_KEY);
  if (secret) headers.authorization = `Bearer ${secret}`;
  if (body !== undefined) headers["content-type"] = "application/json";
  let response, answer;
  try {
    response = await fetch(rawQuery ? `${url}?${rawQuery}` : url, {
      method,
      headers,
      ...(body !== undefined && { body: JSON.stringify(body) }),
    });
    const text = await response.text();
    answer = text ? JSON.parse(text) : undefined;
  } catch {
    throw new Error(NO_ANSWER);
  }
  if (response.ok) return answer;
  if (response.status === 401) await queryClient.invalidateQueries(stateQuery);
  const sentence = (answer as Refusal | undefined)?.error;
  throw sentence ? new Refused(sentence, response.status) : new Error(NO_ANSWER);
}

export const TEN_SECONDS = 10_000;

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

export const stateQuery = queryOptions({
  queryKey: ["state"],
  queryFn: async () => (await api("GET /api/state")).state,
});

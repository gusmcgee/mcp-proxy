import { queryOptions } from "@tanstack/react-query";
import { api, queryClient } from "../api";
import type * as Api from "../api.gen";
import { profilesQuery } from "./profiles";

type ComesWithSigningIn = { account?: string | null; problem?: keyof typeof PROBLEMS | null };
export type Login = Api.Login & ComesWithSigningIn;
export type LoginHere = Login & { on: string[] };

export const PROBLEMS = { sign_in: "Needs sign-in", client_id: "Client ID rejected", no_answer: "Can't reach" };
export const EFFECTS = [
  { effect: "read", title: "Read" },
  { effect: "change", title: "Change" },
  { effect: "delete", title: "Delete or overwrite" },
] as const;

export const loginsQuery = queryOptions({
  queryKey: ["logins"],
  queryFn: (): Promise<Login[]> => api("GET /api/logins"),
});

export const shortAddress = (server: string) => server.replace(/^https:\/\//, "");

export const columnsFor = (logins: Login[]) => ({
  account: logins.some(({ account }) => account),
  problem: logins.some(({ problem }) => problem),
});

export const inOrder = <One extends Login>(logins: One[]) =>
  logins.toSorted((a, b) => Number(!a.problem) - Number(!b.problem) || (a.name < b.name ? -1 : 1));

export function loginsOf(profile: Api.Profile, logins: Login[]): LoginHere[] {
  return inOrder(
    logins.flatMap((login) => {
      const here = profile.logins.find((one) => one.login === login.id);
      return here ? [{ ...login, on: here.tools_on }] : [];
    }),
  );
}

export function withSharedTools(logins: LoginHere[]) {
  const groups: LoginHere[][] = [];
  for (const login of logins) {
    const names = new Set(login.tools.map(({ name }) => name));
    const shared = groups.find(
      ([first]) => first!.server === login.server && first!.tools.some(({ name }) => names.has(name)),
    );
    if (shared) shared.push(login);
    else groups.push([login]);
  }
  return groups;
}

export const reload = () =>
  Promise.all(
    [profilesQuery, loginsQuery].map(({ queryKey }) => queryClient.invalidateQueries({ queryKey, refetchType: "all" })),
  );

const keep = (id: string, change: (profile: Api.Profile) => Api.Profile) =>
  queryClient.setQueryData(profilesQuery.queryKey, (profiles) =>
    profiles?.map((profile) => (profile.id === id ? change(profile) : profile)),
  );

export async function putLogins(id: string, logins: number[]) {
  try {
    const changed = await api("PUT /api/profiles/{id}/logins", { path: { id }, body: { logins } });
    keep(id, () => changed);
  } finally {
    void reload();
  }
}

export async function putSwitches(id: string, login: number, { on = [], off = [] }: Partial<Api.Switches>) {
  const path = { id, login };
  try {
    await api("PUT /api/profiles/{id}/logins/{login}/tools", { path, body: { on, off } });
    const change = (tools: string[]) => [...new Set([...tools, ...on])].filter((tool) => !off.includes(tool));
    keep(id, (profile) => ({
      ...profile,
      logins: profile.logins.map((one) => (one.login === login ? { login, tools_on: change(one.tools_on) } : one)),
    }));
  } finally {
    void reload();
  }
}

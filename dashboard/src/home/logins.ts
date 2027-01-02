import { queryOptions } from "@tanstack/react-query";
import { api, queryClient } from "../api";
import type * as Api from "../api.gen";
import { profilesQuery } from "./profiles";

export type Login = Api.Login;
export type LoginHere = Login & { on: string[] };

export const PROBLEMS = {
  sign_in: "Needs sign-in",
  client_id: "Client ID rejected",
  no_answer: "Can't reach",
  unusable: "Doesn't work",
  old_list: "Old tool list",
};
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

export const anyAccount = (logins: Login[]) => logins.some(({ account }) => account);

export function loginsOf(profile: Api.Profile, logins: Login[]): LoginHere[] {
  return logins.flatMap((login) => {
    const here = profile.logins.find((one) => one.login === login.id);
    if (!here) return [];
    const names = login.tools.map(({ name }) => name);
    return [{ ...login, on: names.filter((name) => !here.tools_off.includes(name)) }];
  });
}

export const byName = (a: Login, b: Login) => (a.name < b.name ? -1 : 1);

export function inOrderByServer<One extends Login>(logins: One[]) {
  const problemsFirst = (a: One, b: One) => Number(!a.problem) - Number(!b.problem);
  const groups: One[][] = [];
  for (const login of logins.toSorted((a, b) => problemsFirst(a, b) || byName(a, b))) {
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
    const change = (tools: string[]) => [...new Set([...tools, ...off])].filter((tool) => !on.includes(tool));
    keep(id, (profile) => ({
      ...profile,
      logins: profile.logins.map((one) => (one.login === login ? { login, tools_off: change(one.tools_off) } : one)),
    }));
  } finally {
    void reload();
  }
}

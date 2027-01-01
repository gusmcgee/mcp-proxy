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

export function loginsOf(profile: Api.Profile, logins: Login[]): LoginHere[] {
  return logins.flatMap((login) => {
    const here = profile.logins.find((one) => one.login === login.id);
    return here ? [{ ...login, on: here.tools_on }] : [];
  });
}

export function inOrderByServer<One extends Login>(logins: One[]) {
  const problemsFirst = (a: One, b: One) => Number(!a.problem) - Number(!b.problem);
  const groups: One[][] = [];
  for (const login of logins.toSorted((a, b) => problemsFirst(a, b) || (a.name < b.name ? -1 : 1))) {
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

export async function putLogins(id: string, logins: number[]) {
  try {
    const changed = await api("PUT /api/profiles/{id}/logins", { path: { id }, body: { logins } });
    queryClient.setQueryData(profilesQuery.queryKey, (profiles) =>
      profiles?.map((profile) => (profile.id === id ? changed : profile)),
    );
  } finally {
    void reload();
  }
}

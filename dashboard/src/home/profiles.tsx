import { queryOptions, useQuery, type UseQueryOptions } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { api } from "../api";
import type * as Api from "../api.gen";
import { Button } from "../components/button";
import { Problem } from "../components/problem";

export const profilesQuery = queryOptions({
  queryKey: ["profiles"],
  queryFn: () => api("GET /api/profiles"),
});

export const WithProfiles = ({ children }: { children: (profiles: Api.Profile[]) => ReactNode }) => (
  <Loaded query={profilesQuery} what="The profiles">
    {children}
  </Loaded>
);

export function Loaded<Data, Key extends readonly unknown[]>({
  query,
  what,
  children,
}: {
  query: UseQueryOptions<Data, Error, Data, Key>;
  what: string;
  children: (data: Data) => ReactNode;
}) {
  const { data, failureReason, refetch } = useQuery(query);
  return (
    <>
      {failureReason && (
        <div className="mb-3 flex flex-wrap items-center gap-3">
          <Problem what={`${what} couldn't be loaded.`} error={failureReason} />
          <Button variant="outline" onClick={() => void refetch()}>
            Try again
          </Button>
        </div>
      )}
      {data !== undefined && children(data)}
    </>
  );
}

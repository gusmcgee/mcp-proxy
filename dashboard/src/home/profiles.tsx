import { queryOptions, useQuery } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { api } from "../api";
import type * as Api from "../api.gen";
import { Button } from "../components/button";
import { Problem } from "../components/problem";

export const profilesQuery = queryOptions({
  queryKey: ["profiles"],
  queryFn: () => api("GET /api/profiles"),
});

export function WithProfiles({ children }: { children: (profiles: Api.Profile[]) => ReactNode }) {
  const { data: profiles, failureReason, refetch } = useQuery(profilesQuery);
  return (
    <>
      {failureReason && (
        <div className="mb-3 flex flex-wrap items-center gap-3">
          <Problem what="The profiles couldn't be loaded." error={failureReason} />
          <Button variant="outline" onClick={() => void refetch()}>
            Try again
          </Button>
        </div>
      )}
      {profiles && children(profiles)}
    </>
  );
}

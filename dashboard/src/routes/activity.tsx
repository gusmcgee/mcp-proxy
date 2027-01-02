import { useInfiniteQuery } from "@tanstack/react-query";
import { createRoute } from "@tanstack/react-router";
import { useEffect, useState } from "react";
import { callsQuery, haveSeen } from "../activity/calls";
import { List } from "../activity/list";
import { Button } from "../components/button";
import { Warning } from "../components/problem";
import { Answered } from "../home/profiles";
import { rootRoute } from "./root";

export const activityRoute = createRoute({ getParentRoute: () => rootRoute, path: "/activity", component: Activity });

function Activity() {
  const [all, setAll] = useState(false);
  const loaded = useInfiniteQuery(callsQuery(!all));
  const { data, hasNextPage, isFetchingNextPage, fetchNextPage } = loaded;
  const newest = data?.pages[0]?.newest_end;
  useEffect(() => {
    if (newest) haveSeen(newest);
  }, [newest]);
  return (
    <>
      <div className="flex items-center justify-between gap-3 pb-1 pl-[13px]">
        <div className="flex flex-wrap items-baseline gap-x-3">
          <h2 className="text-lg leading-7">Activity</h2>
          <p className="text-muted-foreground">
            {all ? "Calls of the last 7 days" : "Calls with a problem in the last 7 days"}
          </p>
        </div>
        <Button
          variant="outline"
          aria-pressed={all}
          onClick={() => setAll(!all)}
          className="aria-pressed:border-live aria-pressed:text-live"
        >
          All calls
        </Button>
      </div>
      <Answered query={loaded} what="The calls">
        {({ pages }) => (
          <>
            <Missing count={pages[0]!.missing} />
            {pages[0]!.calls.length > 0 && <List calls={pages.flatMap(({ calls }) => calls)} />}
          </>
        )}
      </Answered>
      {hasNextPage && (
        <Button
          variant="outline"
          disabled={isFetchingNextPage}
          onClick={() => void fetchNextPage()}
          className="mt-3 ml-3"
        >
          Show older calls
        </Button>
      )}
    </>
  );
}

function Missing({ count }: { count: number }) {
  const [calls, they] = count === 1 ? ["1 call is", "it"] : [`${count} calls are`, "they"];
  return (
    count > 0 && (
      <div className="px-[13px] pb-1.5">
        <Warning>
          <span className="text-foreground">
            {calls} missing here since the proxy last started, because {they} couldn't be saved.
          </span>
        </Warning>
      </div>
    )
  );
}

import { infiniteQueryOptions, queryOptions } from "@tanstack/react-query";
import { api, queryClient, TEN_SECONDS } from "../api";

const NEWEST_SEEN = "newest_call_seen";

export const newsQuery = queryOptions({
  queryKey: ["news_of_calls"],
  queryFn: async () => {
    const since = localStorage.getItem(NEWEST_SEEN);
    const news = await api("GET /api/calls/news", since ? { rawQuery: `${new URLSearchParams({ since })}` } : {});
    const before = queryClient.getQueryData(newsQuery.queryKey);
    if (before && before.newest_end !== news.newest_end) void queryClient.invalidateQueries({ queryKey: [CALLS] });
    return news;
  },
  refetchInterval: TEN_SECONDS,
});

const CALLS = "calls";

export const callsQuery = (onlyProblems: boolean) =>
  infiniteQueryOptions({
    queryKey: [CALLS, { onlyProblems }],
    queryFn: ({ pageParam: before }) => {
      const wanted = { only_problems: `${onlyProblems}`, ...(before && { before: `${before}` }) };
      return api("GET /api/calls", { rawQuery: `${new URLSearchParams(wanted)}` });
    },
    initialPageParam: 0,
    getNextPageParam: ({ calls, has_older }) => (has_older ? calls.at(-1)!.id : undefined),
  });

export function haveSeen(newest?: string | null) {
  if (!newest || localStorage.getItem(NEWEST_SEEN) === newest) return;
  localStorage.setItem(NEWEST_SEEN, newest);
  void queryClient.invalidateQueries({ queryKey: newsQuery.queryKey });
}

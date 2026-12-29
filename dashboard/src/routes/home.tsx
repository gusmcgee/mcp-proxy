import { useQuery } from "@tanstack/react-query";
import { createRoute } from "@tanstack/react-router";
import { Problem } from "../components/problem";
import { Button } from "../components/ui/button";
import { AddServer } from "../home/add-server";
import { MakeProfile } from "../home/make-profile";
import { Profile, profilesQuery } from "../home/profiles";
import { rootRoute } from "./root";

export const homeRoute = createRoute({ getParentRoute: () => rootRoute, path: "/", component: Home });

function Home() {
  const { data: profiles, failureReason, refetch } = useQuery(profilesQuery);
  return (
    <div className="grid gap-3">
      {failureReason && (
        <div className="flex flex-wrap items-center gap-3">
          <Problem error={failureReason} />
          <Button variant="outline" onClick={() => void refetch()}>
            Try again
          </Button>
        </div>
      )}
      {profiles && (
        <>
          <div className="grid gap-3 lg:grid-cols-[minmax(0,1fr)_minmax(0,3fr)]">
            <MakeProfile />
            <AddServer profiles={profiles} />
          </div>
          {profiles.length === 0 && <FirstSteps />}
          {profiles.map((profile) => (
            <Profile key={profile.id} {...profile} />
          ))}
        </>
      )}
    </div>
  );
}

function FirstSteps() {
  return (
    <ol className="panel grid list-outside list-decimal gap-2 py-4 pr-4 pl-10 marker:font-mono marker:text-muted-foreground">
      <li>Make a profile. It decides which servers an app gets.</li>
      <li>Add a server to it by its URL.</li>
      <li>Give the profile's URL to an app, such as Claude Code or Codex. It signs in through your browser.</li>
    </ol>
  );
}

import { createRoute, Link } from "@tanstack/react-router";
import type * as Api from "../api.gen";
import { AddServer } from "../home/add-server";
import { MakeProfile } from "../home/make-profile";
import { Profile } from "../home/profile";
import { WithProfiles } from "../home/profiles";
import { NotFound, rootRoute } from "./root";

export const homeRoute = createRoute({ getParentRoute: () => rootRoute, path: "/", component: Home });
export const profileRoute = createRoute({ getParentRoute: () => rootRoute, path: "/profiles/$profile", component: OneProfile });

function Home() {
  return <WithProfiles>{(profiles) => <Page profiles={profiles} shown={profiles[0]} />}</WithProfiles>;
}

function OneProfile() {
  const { profile } = profileRoute.useParams();
  return (
    <WithProfiles>
      {(profiles) => {
        const shown = profiles.find(({ id }) => id === profile);
        return shown ? <Page profiles={profiles} shown={shown} /> : <NotFound />;
      }}
    </WithProfiles>
  );
}

function Page({ profiles, shown }: { profiles: Api.Profile[]; shown?: Api.Profile }) {
  return (
    <div className="grid gap-3">
      <div className="grid gap-3 lg:grid-cols-[minmax(0,1fr)_minmax(0,3fr)]">
        <MakeProfile />
        <AddServer profiles={profiles} />
      </div>
      {shown ? <Tabs profiles={profiles} shown={shown} /> : <FirstSteps />}
    </div>
  );
}

function FirstSteps() {
  return (
    <ol className="panel grid list-outside list-decimal gap-1 py-3 pr-3 pl-7 marker:text-muted-foreground">
      <li>Make a profile. It decides which servers an app gets.</li>
      <li>Add a server to it by its URL.</li>
      <li>Give the profile's URL to an app, such as Claude Code or Codex. It signs in through your browser.</li>
    </ol>
  );
}

function Tabs({ profiles, shown }: { profiles: Api.Profile[]; shown: Api.Profile }) {
  return (
    <div>
      <nav aria-label="Profiles" className="flex flex-wrap items-center gap-1 max-sm:gap-y-2">
        {profiles.map(({ id, name }) => (
          <Link
            key={id}
            to="/profiles/$profile"
            params={{ profile: id }}
            aria-current={id === shown.id ? "page" : undefined}
            className="flex min-h-7 min-w-0 items-center rounded-control px-[13px] py-1 font-medium wrap-anywhere text-muted-foreground hover:bg-card aria-[current]:bg-muted aria-[current]:font-semibold aria-[current]:text-foreground pointer-coarse:min-h-10"
          >
            {name}
          </Link>
        ))}
      </nav>
      <Profile key={shown.id} {...shown} />
    </div>
  );
}

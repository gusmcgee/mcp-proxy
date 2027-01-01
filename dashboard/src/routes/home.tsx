import { createRoute, Link } from "@tanstack/react-router";
import type * as Api from "../api.gen";
import { Button, LOOKS_LIKE_A_BUTTON } from "../components/button";
import { Sign } from "../components/problem";
import { FirstSteps, NewProfile } from "../home/new-profile";
import { type Login, loginsOf, loginsQuery } from "../home/logins";
import { AddLogins } from "../home/pick-logins";
import { Profile } from "../home/profile";
import { Loaded, WithProfiles } from "../home/profiles";
import { NotFound, rootRoute } from "./root";

export const homeRoute = createRoute({ getParentRoute: () => rootRoute, path: "/", component: Home });
export const profileRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/profiles/$profile",
  component: OneProfile,
});

function Home() {
  return (
    <WithProfiles>
      {(profiles) => (profiles[0] ? <Tabs profiles={profiles} shown={profiles[0]} /> : <FirstSteps />)}
    </WithProfiles>
  );
}

function OneProfile() {
  const { profile } = profileRoute.useParams();
  return (
    <WithProfiles>
      {(profiles) => {
        const shown = profiles.find(({ id }) => id === profile);
        return shown ? <Tabs profiles={profiles} shown={shown} /> : <NotFound />;
      }}
    </WithProfiles>
  );
}

function Tabs(props: { profiles: Api.Profile[]; shown: Api.Profile }) {
  return (
    <Loaded query={loginsQuery} what="The logins">
      {(logins) => <TabsWithLogins logins={logins} {...props} />}
    </Loaded>
  );
}

function TabsWithLogins({ profiles, shown, logins }: { profiles: Api.Profile[]; shown: Api.Profile; logins: Login[] }) {
  return (
    <>
      <div className="flex flex-wrap items-center gap-1 max-sm:gap-y-2">
        <nav aria-label="Profiles" className="contents">
          {profiles.map((profile) => {
            const { id, name } = profile;
            const broken = loginsOf(profile, logins).some(({ problem }) => problem);
            return (
              <Link
                key={id}
                to="/profiles/$profile"
                params={{ profile: id }}
                aria-current={id === shown.id ? "page" : undefined}
                className="flex min-h-7 min-w-0 items-center gap-1.5 rounded-control px-[13px] py-1 font-medium wrap-anywhere text-muted-foreground hover:bg-card aria-[current]:bg-muted aria-[current]:font-semibold aria-[current]:text-foreground pointer-coarse:min-h-10"
              >
                {name}
                {broken && (
                  <span className="text-problem">
                    <Sign />
                    <span className="sr-only">has a problem</span>
                  </span>
                )}
              </Link>
            );
          })}
        </nav>
        <NewProfile logins={logins} />
        <div className="ml-auto flex gap-2">
          <AddLogins
            key={shown.id}
            profile={shown}
            logins={logins}
            opener={(open) => (
              <Button variant="outline" onClick={open}>
                Add logins
              </Button>
            )}
          />
          <Link to="/profiles/$profile/new-login" params={{ profile: shown.id }} className={LOOKS_LIKE_A_BUTTON}>
            New login
          </Link>
        </div>
      </div>
      <Profile key={shown.id} profile={shown} logins={logins} />
    </>
  );
}

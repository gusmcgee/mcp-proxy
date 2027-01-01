import { createRoute } from "@tanstack/react-router";
import { WithProfiles } from "../home/profiles";
import { NewLogin } from "../logins/new";
import { NotFound, rootRoute } from "./root";

export const newLoginRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/new-login",
  component: () => <WithProfiles>{(profiles) => <NewLogin profiles={profiles} />}</WithProfiles>,
});

export const newLoginForProfileRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/profiles/$profile/new-login",
  component: ForProfile,
});

function ForProfile() {
  const { profile: id } = newLoginForProfileRoute.useParams();
  return (
    <WithProfiles>
      {(profiles) =>
        profiles.some((profile) => profile.id === id) ? <NewLogin profiles={profiles} from={id} /> : <NotFound />
      }
    </WithProfiles>
  );
}

import { createRoute, Link } from "@tanstack/react-router";
import { LOOKS_LIKE_A_BUTTON } from "../components/button";
import { loginsQuery } from "../home/logins";
import { Loaded, WithProfiles } from "../home/profiles";
import { List } from "../logins/list";
import { rootRoute } from "./root";

export const loginsRoute = createRoute({ getParentRoute: () => rootRoute, path: "/logins", component: Logins });

function Logins() {
  return (
    <WithProfiles>
      {(profiles) => (
        <Loaded query={loginsQuery} what="The logins">
          {(logins) => (
            <>
              <div className="flex items-center justify-between pb-1 pl-[13px]">
                <h2 className="text-lg leading-7">Logins</h2>
                <Link to="/new-login" className={LOOKS_LIKE_A_BUTTON}>
                  New login
                </Link>
              </div>
              {logins.length > 0 ? (
                <List logins={logins} profiles={profiles} />
              ) : (
                <p className="mx-px border-t border-border px-3 py-1.5">No logins yet.</p>
              )}
            </>
          )}
        </Loaded>
      )}
    </WithProfiles>
  );
}

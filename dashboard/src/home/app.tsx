import { useState } from "react";
import { api, queryClient } from "../api";
import type { ConnectedApp } from "../api.gen";
import { Dialog } from "../components/dialog";
import { Menu, MenuItem } from "../components/menu";
import { profilesQuery } from "./profiles";

export function App({ id, name, last_used_at, profile }: ConnectedApp & { profile: string }) {
  const [removing, setRemoving] = useState(false);

  async function remove() {
    await api("DELETE /api/apps/{id}", { path: { id } });
    await queryClient.invalidateQueries(profilesQuery);
  }

  return (
    <li className="flex min-h-7 min-w-0 items-center gap-2 max-sm:w-full max-sm:justify-between">
      <p className="min-w-0 wrap-anywhere">
        {name}{" "}
        <span className="ml-1 text-muted-foreground">
          {last_used_at ? (
            <>
              used <LastUsed at={last_used_at} />
            </>
          ) : (
            "not used yet"
          )}
        </span>
      </p>
      <Menu label={`More for ${name}`}>
        <MenuItem onPick={() => setRemoving(true)}>Remove</MenuItem>
      </Menu>
      <Dialog
        open={removing}
        title={`Remove ${name}?`}
        action="Remove"
        change={remove}
        onClose={() => setRemoving(false)}
      >
        <p>
          It loses access to the profile <b>{profile}</b> until you connect and approve it again.
        </p>
      </Dialog>
    </li>
  );
}

function LastUsed({ at }: { at: string }) {
  const [now] = useState(() => new Date());
  const date = new Date(at);
  const isToday = date.toDateString() === now.toDateString();
  const year = date.getFullYear() === now.getFullYear() ? undefined : "numeric";
  const shown = isToday
    ? date.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })
    : date.toLocaleDateString(undefined, { year, month: "short", day: "numeric" });
  return <time dateTime={at}>{shown}</time>;
}

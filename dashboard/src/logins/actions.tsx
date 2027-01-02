import { useState } from "react";
import { api } from "../api";
import type * as Api from "../api.gen";
import { Dialog } from "../components/dialog";
import { Menu, MenuItem } from "../components/menu";
import { type Login, reload } from "../home/logins";
import { HeaderField, KeyField, NoteField, UrlField } from "./fields";
import { asOwnClient, Callback, ClientFields, NO_CLIENT, OptionalSettings, PermissionsField } from "./own-client";

export type Question = "note" | "access" | "settings" | "permissions" | "delete";

export const ACCESS = {
  key: { action: "Change key", title: "Change the key of", asks: "New key" },
  address: { action: "Change address", title: "Change the address of", asks: "New address" },
  open: { action: "Add key", title: "Add a key to", asks: "Key" },
  sign_in: { action: "Change client ID", title: "Change the client ID of", asks: "New client ID" },
};

export const signInAgain = (id: number, body: Api.SignInAgain) =>
  api("POST /api/logins/{id}/sign-in", { path: { id }, body });

const LIST = new Intl.ListFormat("en-GB");

export function Actions({
  login: { id, name, note, kind, permissions },
  profiles,
  asking,
  onAsk,
  onSignIn,
}: {
  login: Login;
  profiles: Api.Profile[];
  asking?: Question;
  onAsk: (question?: Question) => void;
  onSignIn: () => void;
}) {
  const [newNote, setNewNote] = useState("");
  const [newAccess, setNewAccess] = useState("");
  const [header, setHeader] = useState("");
  const [typed, setTyped] = useState(NO_CLIENT);
  const [scopes, setScopes] = useState("");
  const access = ACCESS[kind];
  const hasNoKeyOfItsOwn = kind === "open" || kind === "address";
  const path = { id };
  const change = (body: Api.ChangedLogin) => api("PATCH /api/logins/{id}", { path, body }).finally(reload);

  const signIn = async (body: Api.SignInAgain) => location.assign((await signInAgain(id, body)).go);

  function signInWithSettings() {
    const { client, secret, scopes, extra } = typed;
    return signIn({ ...((client || secret) && { own_client: asOwnClient(typed) }), scopes, extra });
  }

  async function changeAccess() {
    if (kind === "sign_in") return signIn({ own_client: asOwnClient(typed) });
    if (kind === "address") return change({ url: newAccess });
    return change({ key: newAccess, ...(header && { key_header: header }) });
  }

  function askForNote() {
    setNewNote(note);
    onAsk("note");
  }

  function askForPermissions() {
    setScopes(permissions.join(" "));
    onAsk("permissions");
  }

  function forgetAccess() {
    setNewAccess("");
    setHeader("");
    setTyped(NO_CLIENT);
    onAsk();
  }

  const ownClient = { typed, onTyped: (change: Partial<typeof NO_CLIENT>) => setTyped({ ...typed, ...change }) };
  const callback = <Callback address={`${location.origin}/signed-in`} />;

  return (
    <>
      <Menu label={`More for ${name}`}>
        <MenuItem onPick={askForNote}>Change note</MenuItem>
        {kind !== "key" && <MenuItem onPick={onSignIn}>{kind === "sign_in" ? "Sign in again" : "Sign in"}</MenuItem>}
        {hasNoKeyOfItsOwn && <MenuItem onPick={() => onAsk("settings")}>Sign in with settings</MenuItem>}
        <MenuItem onPick={() => onAsk("access")}>{access.action}</MenuItem>
        {kind === "sign_in" && <MenuItem onPick={askForPermissions}>Change permissions</MenuItem>}
        <MenuItem onPick={() => onAsk("delete")}>Delete</MenuItem>
      </Menu>
      <Dialog
        open={asking === "note"}
        title={`Change the note of ${name}`}
        action="Change note"
        change={() => change({ note: newNote })}
        onClose={onAsk}
      >
        <NoteField value={newNote} onValue={setNewNote} />
      </Dialog>
      <Dialog
        open={asking === "access"}
        title={`${access.title} ${name}`}
        action={kind === "sign_in" ? "Sign in" : access.action}
        change={changeAccess}
        onClose={forgetAccess}
      >
        {kind === "sign_in" ? (
          <>
            {callback}
            <ClientFields labelBeside {...ownClient} />
          </>
        ) : kind === "address" ? (
          <UrlField label={access.asks} value={newAccess} onValue={setNewAccess} />
        ) : (
          <KeyField label={access.asks} value={newAccess} onValue={setNewAccess} />
        )}
        {kind === "open" && <HeaderField value={header} onValue={setHeader} />}
      </Dialog>
      <Dialog
        open={asking === "settings"}
        title={`Sign in to ${name} with settings`}
        action="Sign in"
        change={signInWithSettings}
        onClose={forgetAccess}
      >
        {callback}
        <ClientFields labelBeside optional {...ownClient} />
        <OptionalSettings {...ownClient} />
      </Dialog>
      <Dialog
        open={asking === "permissions"}
        title={`Change the permissions of ${name}`}
        action="Sign in"
        change={() => signIn({ scopes })}
        onClose={onAsk}
      >
        <PermissionsField value={scopes} onValue={setScopes} />
      </Dialog>
      <Dialog
        open={asking === "delete"}
        title={`Delete ${name}?`}
        action="Delete login"
        change={() => api("DELETE /api/logins/{id}", { path }).finally(reload)}
        onClose={onAsk}
      >
        <p>
          <Leaves profiles={profiles.map(({ name }) => name)} />
          {kind === "key" && " Its key is deleted too."}
          {kind === "sign_in" && " Its sign-in is deleted too."}
        </p>
      </Dialog>
    </>
  );
}

function Leaves({ profiles }: { profiles: string[] }) {
  if (profiles.length === 0) return "No profile has it.";
  return (
    <>
      It leaves the {profiles.length === 1 ? "profile" : "profiles"}{" "}
      {LIST.formatToParts(profiles).map(({ type, value }, i) => (type === "element" ? <b key={i}>{value}</b> : value))}.
    </>
  );
}

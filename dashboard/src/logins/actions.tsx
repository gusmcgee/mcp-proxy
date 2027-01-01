import { useState } from "react";
import { api } from "../api";
import type * as Api from "../api.gen";
import { Dialog } from "../components/dialog";
import { Field } from "../components/field";
import { Menu, MenuItem } from "../components/menu";
import { type Login, reload } from "../home/logins";
import { HeaderField, KeyField, UrlField } from "./fields";
import { asOwnClient, Callback, ClientFields, NO_CLIENT } from "./own-client";

export type Question = "note" | "access" | "delete";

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
  login: { id, name, note, kind },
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
  const access = ACCESS[kind];
  const path = { id };
  const change = (body: Api.ChangedLogin) => api("PATCH /api/logins/{id}", { path, body }).finally(reload);

  async function changeAccess() {
    if (kind === "sign_in") return location.assign((await signInAgain(id, { own_client: asOwnClient(typed) })).go);
    if (kind === "address") return change({ url: newAccess });
    return change({ key: newAccess, ...(header && { key_header: header }) });
  }

  function askForNote() {
    setNewNote(note);
    onAsk("note");
  }

  function forgetAccess() {
    setNewAccess("");
    setHeader("");
    setTyped(NO_CLIENT);
    onAsk();
  }

  return (
    <>
      <Menu label={`More for ${name}`}>
        <MenuItem onPick={askForNote}>Change note</MenuItem>
        {kind === "sign_in" && <MenuItem onPick={onSignIn}>Sign in again</MenuItem>}
        {kind !== "open" && <MenuItem onPick={() => onAsk("access")}>{access.action}</MenuItem>}
        <MenuItem onPick={() => onAsk("delete")}>Delete</MenuItem>
      </Menu>
      <Dialog
        open={asking === "note"}
        title={`Change the note of ${name}`}
        action="Change note"
        change={() => change({ note: newNote })}
        onClose={onAsk}
      >
        <Field label="Note to apps" value={newNote} onValue={setNewNote} autoComplete="off" />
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
            <Callback address={`${location.origin}/signed-in`} />
            <ClientFields labelBeside typed={typed} onTyped={(change) => setTyped({ ...typed, ...change })} />
          </>
        ) : kind === "address" ? (
          <UrlField label={access.asks} value={newAccess} onValue={setNewAccess} />
        ) : (
          <KeyField label={access.asks} value={newAccess} onValue={setNewAccess} />
        )}
        {kind === "open" && <HeaderField value={header} onValue={setHeader} />}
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

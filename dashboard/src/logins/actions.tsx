import { useState } from "react";
import { api } from "../api";
import type * as Api from "../api.gen";
import { Dialog } from "../components/dialog";
import { Field } from "../components/field";
import { Menu, MenuItem } from "../components/menu";
import { type Login, reload } from "../home/logins";
import { HeaderField, KeyField, UrlField } from "./fields";

export type Question = "note" | "access" | "delete";

export const ACCESS = {
  key: { action: "Change key", title: "Change the key of", asks: "New key" },
  address: { action: "Change address", title: "Change the address of", asks: "New address" },
  open: { action: "Add key", title: "Add a key to", asks: "Key" },
  sign_in: undefined,
};

const LIST = new Intl.ListFormat("en-GB");

export function Actions({
  login: { id, name, note, kind },
  profiles,
  asking,
  onAsk,
}: {
  login: Login;
  profiles: Api.Profile[];
  asking?: Question;
  onAsk: (question?: Question) => void;
}) {
  const [newNote, setNewNote] = useState("");
  const [newAccess, setNewAccess] = useState("");
  const [header, setHeader] = useState("");
  const access = ACCESS[kind];
  const path = { id };
  const change = (body: Api.ChangedLogin) => api("PATCH /api/logins/{id}", { path, body }).finally(reload);

  function changeAccess() {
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
    onAsk();
  }

  return (
    <>
      <Menu label={`More for ${name}`}>
        <MenuItem onPick={askForNote}>Change note</MenuItem>
        {kind !== "open" && access && <MenuItem onPick={() => onAsk("access")}>{access.action}</MenuItem>}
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
      {access && (
        <Dialog
          open={asking === "access"}
          title={`${access.title} ${name}`}
          action={access.action}
          change={changeAccess}
          onClose={forgetAccess}
        >
          {kind === "address" ? (
            <UrlField label={access.asks} value={newAccess} onValue={setNewAccess} />
          ) : (
            <KeyField label={access.asks} value={newAccess} onValue={setNewAccess} />
          )}
          {kind === "open" && <HeaderField value={header} onValue={setHeader} />}
        </Dialog>
      )}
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

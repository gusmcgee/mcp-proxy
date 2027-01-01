import { useState } from "react";
import { api } from "../api";
import type * as Api from "../api.gen";
import { Dialog } from "../components/dialog";
import { Field } from "../components/field";
import { Menu, MenuItem } from "../components/menu";
import { type Login, reload } from "../home/logins";
import { KeyField } from "./key-field";

export type Question = "note" | "key" | "delete";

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
  const [newKey, setNewKey] = useState("");
  const path = { id };
  const change = (body: Api.ChangedLogin) => api("PATCH /api/logins/{id}", { path, body }).finally(reload);

  function askForNote() {
    setNewNote(note);
    onAsk("note");
  }

  function forgetKey() {
    setNewKey("");
    onAsk();
  }

  return (
    <>
      <Menu label={`More for ${name}`}>
        <MenuItem onPick={askForNote}>Change note</MenuItem>
        {kind === "key" && <MenuItem onPick={() => onAsk("key")}>Change key</MenuItem>}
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
        open={asking === "key"}
        title={`Change the key of ${name}`}
        action="Change key"
        change={() => change({ key: newKey })}
        onClose={forgetKey}
      >
        <KeyField label="New key" value={newKey} onValue={setNewKey} />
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

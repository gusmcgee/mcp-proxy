import { QueryClientProvider } from "@tanstack/react-query";
import { Activity, StrictMode, useState } from "react";
import { createRoot } from "react-dom/client";
import { queryClient } from "../../src/api";
import { Button } from "../../src/components/button";
import { Checkbox } from "../../src/components/checkbox";
import { Dialog } from "../../src/components/dialog";
import { Field } from "../../src/components/field";
import { Menu, MenuItem } from "../../src/components/menu";
import { Switch } from "../../src/components/switch";
import "../../src/index.css";

async function askTheTest(what: string) {
  const response = await fetch(`/ask/${what}`, { method: "POST" });
  if (!response.ok) throw new Error(await response.text());
}

const TOOLS = ["search_messages", "read_message", "list_labels"];

function Parts({ endSession }: { endSession: () => void }) {
  const [on, setOn] = useState(["mail_home search_messages", "mail_work search_messages", "mail_work read_message"]);
  const [picked, setPicked] = useState(["mail_home"]);
  const [name, setName] = useState("");
  const [url, setUrl] = useState("https://mail.example/mcp");
  const [open, setOpen] = useState<"rename" | "delete">();
  const [done, setDone] = useState("nothing yet");
  const change = (tool: string) => async (now: boolean) => {
    await askTheTest(tool);
    setOn((before) => (now ? [...before, tool] : before.filter((other) => other !== tool)));
  };
  return (
    <>
      <section aria-label="Tools" className="panel">
        <div className="flex min-h-8 items-center gap-4 border-b border-border pr-1.5 pl-3 pointer-coarse:min-h-11">
          <h2>mail</h2>
          <p className="min-w-0 truncate text-muted-foreground">Last done: {done}</p>
          <Button small className="ml-auto">
            Sign in again
          </Button>
          <Menu label="More for mail_home">
            <MenuItem onPick={() => setDone("Turn on Read")}>Turn on Read</MenuItem>
            <MenuItem onPick={() => setOpen("rename")}>Rename</MenuItem>
            <MenuItem onPick={() => setOpen("delete")}>Delete</MenuItem>
          </Menu>
        </div>
        <ul className="px-3 py-1">
          {TOOLS.map((tool) => (
            <li
              key={tool}
              className="grid min-h-6 grid-cols-[auto_auto_1fr] items-center gap-x-2.5 pointer-coarse:min-h-10"
            >
              <Switch
                label={`${tool} for mail_home`}
                on={on.includes(`mail_home ${tool}`)}
                change={change(`mail_home ${tool}`)}
                withoutEffect
              />
              <Switch
                label={`${tool} for mail_work`}
                on={on.includes(`mail_work ${tool}`)}
                change={change(`mail_work ${tool}`)}
              />
              <span className="font-mono text-xs">{tool}</span>
            </li>
          ))}
        </ul>
      </section>
      <form className="panel grid gap-3 p-4">
        <Field label="Server URL" mono value={url} onValue={setUrl} />
        <Field label="Profile name" hint="Only you see it" value={name} onValue={setName} />
        <fieldset className="flex gap-4">
          <legend className="font-medium">Logins</legend>
          {["mail_home", "mail_work"].map((login) => (
            <Checkbox
              key={login}
              checked={picked.includes(login)}
              onValue={(yes) => setPicked(yes ? [...picked, login] : picked.filter((other) => other !== login))}
            >
              {login}
            </Checkbox>
          ))}
        </fieldset>
        <div className="flex gap-2">
          <Button>Save</Button>
          <Button variant="outline">Cancel</Button>
          <Button variant="quiet">Copy URL</Button>
          <Button disabled>Busy</Button>
        </div>
      </form>
      <Dialog
        open={open === "rename"}
        title="Rename mail_home"
        action="Rename"
        change={() => askTheTest("rename").finally(() => name === "too late" && endSession())}
        onClose={() => setOpen(undefined)}
      >
        <Field label="New name" value={name} onValue={setName} />
      </Dialog>
      <Dialog
        open={open === "delete"}
        title="Delete mail_home?"
        action="Delete"
        change={() => askTheTest("delete")}
        onClose={() => setOpen(undefined)}
      >
        <p>It leaves the profiles general and work. You can't undo this.</p>
      </Dialog>
    </>
  );
}

function PartsWhileSignedIn() {
  const [signedIn, setSignedIn] = useState(true);
  return (
    <main className="mx-auto grid max-w-3xl gap-3 px-5 pt-3 pb-6">
      <h1 className="text-lg">Parts</h1>
      {!signedIn && <Button onClick={() => setSignedIn(true)}>Sign in</Button>}
      <Activity mode={signedIn ? "visible" : "hidden"}>
        <Parts endSession={() => setSignedIn(false)} />
      </Activity>
    </main>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <PartsWhileSignedIn />
    </QueryClientProvider>
  </StrictMode>,
);

# MCP Trunk design

What the app does, why, and how it is tested. Code is judged against this file.

- The app is built one milestone at a time. The last one with [examples](#examples) is the one being built, and later ones aren't built yet. Something described here that isn't built yet is not a problem. Something built that isn't described here is.
- To change what the app does, change this file first, in its own pull request. The maintainer approves it.
- Progress isn't recorded here. It's in the [milestones](https://github.com/gusmcgee/mcp-trunk/milestones), in the order of the [roadmap](#roadmap).

## Purpose

One private place to manage MCP servers and their logins. You sign in to each server once, group logins into profiles, and connect any app to a profile with one browser sign-in. It works like a password manager for MCP servers.

**The problem it solves:** apps such as Claude Code and Codex each keep their own server list and logins. Using two accounts on one server, or different accounts per project, means setting all of it up again in every app and project.

**v1 is done when** the [15 uses](#uses) and the checks below them work.

**It has failed if** a call ever goes through a different login than the one the app named, or if adding the next app, project or account is more work than doing it by hand.

**Not in v1:**

- several users, roles, sign-up or public access
- servers started by a command, and `/sse` servers
- MCP prompt templates and resources
- approval prompts that open a web link instead of showing a form. They fail with a clear message.

## Decisions

These are settled. Changing one needs the maintainer.

| Decision | Why |
|---|---|
| It works with any MCP server that has a URL. No code, screen or build step is for a particular service. | MCP is a protocol. Something unusual, such as an extra sign-in parameter, is an optional setting any login can use. |
| Servers by URL only | Running commands for users is the hardest part to make safe with several users later. |
| One user now, several later, public after that, maybe | The rules that keep this possible are under Direction in `CLAUDE.md`. |
| It runs the same way on any host with Docker, from a laptop to a server, on x86 and ARM | There is one app to build and test. It runs all day, so idle use stays low, and no JavaScript runs in the backend. |
| Servers on your own computer work by their `localhost` address | That's how they are set up everywhere else. |
| A container per part, under Docker Compose | Clear separation, and closest to a version for several users. One container with SQLite would have been less to run. |
| Rust backend, React dashboard, plain Postgres | Low idle use, and a database that can grow with more users. |
| Apps sign in through the browser, like with any remote MCP server | One sign-in gives an app a whole profile, and it still works when the app goes public. |
| The proxy translates new-style approval prompts for older apps | Otherwise one old app would lose the prompts of every newer server. |
| Every tool starts switched on, and only you switch one off | A server should work as soon as you add it, as it would without the proxy. What that means for safety is under [Safety](#safety). |
| Tests use test servers only, never a real account | Agents can then run every sign-in themselves, with demo passwords. |
| Its own app instead of [MCPHub](https://github.com/samanhappy/mcphub) | MCPHub covers much of this, but is built for many users and stored tokens unencrypted in the mode we tried. |

## How it works

| Thing | What it is |
|---|---|
| Server | An upstream MCP URL |
| Login | One account on a server, with a label, a note and its credentials. A server can have several, and a login can be in several profiles |
| Profile | A URL with a random ID, plus the logins and tools it exposes |
| Tool switch | One per profile, login and tool: on or off |
| App access | One app's permission to use one profile, under the name you gave it when you approved it. Removable on its own |
| Activity | One row per call: time, app, profile, login, tool, result and duration |

```mermaid
flowchart LR
  subgraph app["Apps"]
    A["Claude Code"]
    B["Codex"]
  end
  A -->|own access| P["Profile: project"]
  B -->|own access| G["Profile: general"]
  P --> W["Login: work"]
  P --> H["Login: home"]
  G --> H
  G --> N["Login: notes"]
  W --> M["Mail server"]
  H --> M
  N --> O["Notes server"]
```

### Signing in to servers

| Type | Used when |
|---|---|
| None | The server is open |
| Fixed key | It takes a key, in a header or in the URL. It's encrypted either way |
| Automatic sign-in | It lets the proxy register itself |
| Your own client ID | It needs a client ID made by hand, often with a secret |

- Your password goes only to the server's own page, never to the proxy.
- If you leave that page, say no there or take longer than ten minutes, nothing is saved. After a no, the dashboard says so.
- If a server that needed no key starts to want a sign-in on its own page, the login can sign in there with "Sign in" in its menu. It keeps its name, its profiles and its switches.
- A fixed key is tried before it's saved. If the server refuses it, the page says so and nothing is saved.
- A login with your own client ID has two optional settings: extra sign-in parameters and starting permissions. It can reuse another login's client ID and secret, and offers those of logins without a problem first. The setup screen shows the callback address to copy and links to the server's own instructions.
- **Permissions can be changed later,** with "Change permissions" in the login's menu, for any login that signs in on a page. The field holds the ones that you typed, or the server's own suggestion if you typed none, and those that tools needed since. What you enter takes their place once that sign-in has worked. The ones that say who you are and renew the access are always asked for. So a permission that the server refuses doesn't cost you the login.
- **A shared client ID is corrected once.** After a sign-in with a corrected secret has worked, every other login with the same client ID at the same sign-in server gets that secret too. Another client ID changes only its own login.
- **Account check:** if the server's sign-in can report who signed in (OpenID), you see that account before a new login is saved, by its email address if there is one. Signing in again with the same account saves it at once. With a different one it's refused, the message names that one, and the login keeps working as before.
- **Sometimes two accounts can't be compared,** because a server moved to another sign-in server, or numbers its accounts anew for each client ID. Then a different number doesn't mean a different account. The proxy shows you both and saves nothing until you confirm that it's the same one. It never goes by the email address, because a server can give one to somebody else.
- **One account can't be two logins on a server.** A browser that is still signed in there hands over the same account again without asking, so this happens easily. The proxy asks the server to let you pick an account, if the server can do that. If the same one still comes back, it says which login already has it. An open server or a fixed key doesn't say whose it is, so nothing is compared there.
- **When there's no way to check,** the proxy shows "account not confirmed", names the logins you already have on that server, and saves nothing until you confirm.
- **Refreshes** run when a login's access has run out or the server refuses it, one at a time per login. They always finish and save, even if the call that started them is cancelled. A call that the server refused for its access is sent once more after the refresh. The login needs a new sign-in only if the refresh or that second try is refused too. If the address for refreshes has moved, the proxy finds the new one in what the server publishes, as long as it's the same sign-in server. If it's another one, the login needs a new sign-in. After the server has refused a refresh for good, calls say so without asking it again, and one call a minute tries once more.
- **Automatic sign-in** uses MCP's older registration method. The newest one needs a public web page about the proxy, so a server that accepts only that needs your own client ID.
- **Deleting a login** removes its credentials and takes it out of every profile. Its past activity stays under the old login, also when a new one gets the same label. A new login starts from nothing: in no profile, and with none of the old one's switches.

### Connecting apps

You add the profile's URL, the app opens your browser, and you approve it on a proxy page. The page names the profile, says where the browser returns, and warns that the app chose its own name.

```mermaid
sequenceDiagram
  participant A as App
  participant B as Your browser
  participant P as Proxy
  A->>P: Connect to the profile URL
  P-->>A: Not approved yet, here is where to ask
  A->>B: Open the approval page
  B->>P: Dashboard login, then Approve
  P-->>A: One-time code, through the browser
  A->>P: Swap the code for its own access
  A->>P: Use tools, access renews by itself
```

- The approval page shows the account and state of every login in the profile, and names each switched-on tool that can change or delete something. If there are more than ten, it says how many, and their names are in a list that you open. Otherwise a long list would push what you check, and the Approve button, out of sight.
- You name the app there, such as "Claude Code (laptop)", because two copies of one app introduce themselves the same way. The field starts with what the app calls itself, with a number if the profile has that name already. Two apps of one profile can't share a name. In the dashboard, an app says which other profiles have an app of the same name.
- The approve button works only once the page has been in front for a moment, so another page can't trick you into clicking it.
- Any app on your computer can ask this way, not only known ones. The browser only ever returns to an address on that computer.
- Approving an app needs the dashboard login. The dashboard and the approval page share one login check, in one place.
- An app's token works on one profile only and lasts an hour. It renews itself until the app goes unused for 90 days.
- Removing an app in the dashboard cuts it off on its next call.
- The proxy never gives an app a server's credentials, or a server an app's token.
- **If a server repeats a credential,** the proxy puts `[hidden]` in place of a login's access, its client secret or a key from the key field. It leaves one under 8 characters, which could be an ordinary word, and can't recognize one that the server has changed.
- **A key in a server's address is less safe.** If the server repeats it, the proxy hides it only in errors, and only from 16 characters. Anywhere else it could also be an id that the next call needs, and hiding that would break tools. So use the key field if the server takes the key in a header.
- An app that can't open a browser gets its own named key for one profile, shown once.
- If an app loses the reply to a refresh and asks again, it gets the same reply, until a minute after it first used what was in it. An older refresh token, or a one-time code used twice, counts as stolen and ends the access, and you approve the app again.

### Tools

- Names are `<login>__<tool>`. Labels are lowercase, at most 16 characters, can't contain `__` and never change. Two logins never share one.
- Calls are routed by a stored lookup, not by splitting the name.
- Each profile has a switch per tool, checked on every call. The answer to a call of a tool that's off says that it's switched off.
- Every tool starts on, whatever its server's labels say. That goes for all tools of a login you add to a profile, and for a tool that the server adds later.
- Only you turn a tool off or on. It stays as you left it, also when the server changes it, or removes it and brings it back. Taking a login out of a profile forgets its switches there.
- What a server says about its tools is passed on as it is, also after a change. Nothing is marked or held back.
- The last good tool list is saved, and apps get that one at once. So one slow server can't stall a profile. One that never gave a list is left out until it does, and only the first request waits for it, at most ten seconds. Others that come meanwhile wait two at most. When an app or the dashboard asks for a list that is over a minute old, the server is asked for changes in the background, with one such request per login at a time.
- A server's list of tools can have up to 2 MB, on up to 64 pages. A longer one is refused with a message that says so, and is never cut. A login that already has a good list keeps it.
- An answer may have up to 16 MiB, a larger one ends only its own call.
- Each profile gives apps a short list of its accounts and notes, because Claude Code reads that before tool descriptions. It cuts after 2048 bytes, so with many logins the proxy shortens long notes. Put what matters first.
- The proxy never repeats a call whose result is unknown. It says so instead.
- It passes on progress messages and cancellations. After four minutes with no reply or progress for a call, it ends the call, before the apps' own five-minute limit, and says that the result isn't known. Waiting for you to answer a prompt doesn't count. A silent tool says nothing about its login, so the proxy asks the server for its list, and only if that fails too does the login show "Can't reach".
- An app that is already open may show a tool you turned on, or a login you added, only in its next session. So when you put a login in a profile that has apps, the page says to open them again. A tool you turn off is refused at once.

### Approval prompts

A server's prompt goes to the app that made the call, and only that one. It starts with the login's label, so you can see which account is asking. The proxy never approves anything itself.

```mermaid
sequenceDiagram
  participant A as App (older MCP)
  participant P as Proxy
  participant S as Server (newer MCP)
  A->>P: Call work__send_message
  Note over P: Check the app's access and the tool switch
  P->>S: send_message, with the work login
  S-->>P: Needs approval first
  P->>A: Prompt: [work] Send this message?
  A-->>P: You approve
  P->>S: Same call, with your answer
  S-->>P: Sent
  P-->>A: Result
  Note over P: Add to Activity, without the content
```

- The proxy uses the newest MCP version each server has, whatever the app speaks. "Old" means 2025-11-25 and before, "new" means 2026-07-28.
- It finds out which one a server has, also if an old server answers a question in the new version with an error, an empty answer or nothing at all. A new server that's slow or down for a moment doesn't count as old.
- New-style prompts are translated for older apps.
- A profile with an old-only server offers apps only the old version. That server's prompts then go to the app in the same way. An app that was open before such a server came keeps working with the tools it had.
- An old-only server can't prompt an app that speaks only the new version. Put that server in its own profile. A project can use several profiles.
- On old-version servers, each login gets one connection per app session, because two apps sharing one could receive each other's prompts.
- An old server often doesn't say which call its prompt belongs to. If several calls of one app session wait for it, the oldest one shows the prompt, and your yes counts only while the tools of all of them are still switched on. If the tool's result arrives while its prompt is still open, the app gets it only after you answered, or after two minutes, because the prompt would end with its call.
- Your answer counts only for the login that asked. If that login was changed or replaced meanwhile, the app hears that, and the next call asks again.
- If a prompt can't be shown or nobody answers it, the server hears that, never a no.

### When something breaks

A login with a problem shows which one it is, why, and what to do. Only its own tools are affected:

| Problem | What happened | The page says |
|---|---|---|
| Needs sign-in | The server refuses its access, its key or its address, or wants a sign-in now | "The server refused its key.", and so on for the others |
| Client ID rejected | The client ID or secret is wrong | "The server refused its client ID or secret." |
| Can't reach | The server is down, or the computer it runs on is asleep | "Its server doesn't answer. The login works again when its server does." |
| Can't reach | The server answers with an error of its own, such as 503 | "Its server answers with an error. The login works again when its server does." |
| Can't reach | The separate server that gives out its access doesn't answer | "The server that gives out its access doesn't answer. The login works again when it does." |
| Can't reach | Nothing runs at a `localhost` address | "Nothing answers at localhost:3000.", and what to check |
| Can't reach | The proxy's own part for `localhost` doesn't run | "The proxy's part for localhost isn't running. `docker compose ps --all` shows it." |
| Can't reach | The server's certificate isn't valid | "The certificate of its server isn't valid, so nothing is sent to it." |
| Can't reach | The address leads to the proxy's own computer, or is one that no server should have | "Its address can't be used here. Add the server again by another address, such as its localhost one." |
| Doesn't work | The server answers, but not like an MCP server, such as with a web page | "Its server gives answers that can't be used. Check that it works." |
| Doesn't work | The address only leads to another one | "Its address only leads to another one. Add that one instead." |
| Old tool list | The server's list is too long, or seeing it needs more access than the login has. The tools from before stay | "Its server's list of tools is too long, so its tools are from 12:03." or "Its server's list of tools needs more access than this login has, so its tools are from 12:03." |

- If there's no list from before, that last one is "Doesn't work" too.
- "Needs sign-in" and "Client ID rejected" stay until you solve them or a call works. If the server only refused the login when it was asked for its list, a list that works is enough too. After a refused call it isn't, because some servers list their tools to anyone. "Can't reach" goes away by itself when a list or a call works, and the other two when a list works.
- A login shows one problem. The first two go before the others, and of the others the newest counts.
- A failed call says which login it is and what to do, with the address of the dashboard if that's where you solve it. It says that the server didn't answer only if that's so.
- If only the answer to one call can't be used, the app is told and the login stays as it is, because its other calls may work.
- If a tool needs more access than the login has, the call says so and the login stays as it is. The next sign-in asks for that access.
- Listing tools doesn't prove that a login works, because some servers list them without one. So a refused login can stay unnoticed until the first call.
- When you add a login, the page tells a server that can't be reached from one that says nothing for ten seconds, and from one that answers with an error, which it names.
- No error ever deletes a login.

A call that went wrong is over, so it isn't shown at the login but on "Activity". The word says what matters most, which is whether it happened. **Not done** means that nothing was sent or that the server refused it, so it's safe to try again. **Not known** means that it may have gone through.

| What happened to the call | Result | The page says |
|---|---|---|
| Four minutes of silence | Not known | "The server said nothing for four minutes." |
| The connection broke off, or the server restarted | Not known | "The connection to the server broke off before its answer came." |
| The server answered with an error of its own, such as 503 | Not known | "The server answered with an error instead of a result." |
| The answer can't be used | Not known | "The server's answer couldn't be used." |
| The answer is larger than 16 MiB | Not known | "The server's answer was larger than 16 MB. Ask for less at once." |
| You stopped or updated the proxy | Not known, or Not done if a new server was only waiting for your answer | "The proxy was stopped before the answer came." |
| The proxy ended without warning, such as in a power cut | Not known | "The proxy ended without warning before the answer came." |
| The server can't be reached, or refuses the login | Not done | "The server couldn't be reached." or "The server refused this login.", with a link to the login |
| The server's first answers can't be used, or its address only leads to another one | Not done | "The server couldn't be used.", with a link to the login |
| The login may not do this | Not done | "The login doesn't have enough access for this tool. Sign in again to ask for more." |
| The app can't show a new server's prompt | Not done | "The tool asked a question, and this app can't show any." |
| A new server asks for something that isn't a form | Not done | "The tool needs something that the proxy can't pass on." |
| Nobody answered a new server's prompt | Not done | "Nobody answered the tool's question." |
| While the call was on its way or waited for your answer, the tool was switched off, the app or login removed, or the login changed | Not done | "It was switched off, removed or changed before the call was sent." |
| The proxy had a problem | Not done | "The proxy had a problem of its own. Its log says more." |

- These have the sign for a problem. Other calls have none: one that worked ("Worked"), one where the tool itself answers with an error, such as "file not found" ("Error from the tool"), one that you stopped ("Stopped"), and one that ended with a question, which a new app answers in a call of its own ("Asked you"). Your no to a prompt isn't a problem either.
- An old server asks while its tool already runs. So if its prompt isn't answered, only the tool's own answer says what happened.
- The app is told the same as the page. If its connection broke and the proxy no longer has the answer, such as after a restart, it hears: "The connection to the proxy broke off before the answer came."

### Dashboard

| Screen | What you do there |
|---|---|
| First visit | Set the password, with the one-time code from the backend's log |
| Profiles | The home page, with a tab per profile. See the profile's logins and what's wrong with them, turn their tools on and off, take a login out of the profile, see and remove its apps, and copy its URL. With nothing added yet, it shows the three first steps. A profile without logins offers the ones you have, or a new one if you have none |
| New profile | Name it and pick its logins |
| Add logins | Pick from the logins you have, to put them in a profile |
| Logins | See every login with its server, account, problem and profiles. Change its note, permissions, client ID or key, or its address if the key is in there. Add a key to one without or sign in there, sign in again, or delete it |
| New login | Paste a server's URL. The proxy checks it and says which sign-in it needs, or why it can't use it. Choose a label, a note and profiles, then sign in. It says how many tools the server has, if it tells that before you sign in. All of them will be on, and you turn off the ones you don't want on the profile's page |
| Connect an app | Copy the setup for Claude Code, Codex or another app |
| Sign in, then approve an app | The page an app opens in your browser |
| Activity | See the calls that had a problem, newest first, or all of them with "All calls". Each has its time, app, profile, login, tool, result and how long it took. Filters by profile and login, and calls that the proxy refused from the start, come with the milestone "A complete dashboard" |

- **You notice a problem from every page.** "Logins" in the menu has the sign for a problem and the number of logins that have one. The tab of each profile with such a login has the sign too. "Activity" has it with the number of calls that had a problem since you last looked.
- **An open page keeps itself up to date.** While it's in view, it asks the proxy again every ten seconds.
- **A login in no profile is of no use to an app.** The page says so when you add one without picking a profile, and again before you keep a sign-in.
- Activity is kept for 7 days. It never stores what was sent, returned or asked. Saving a call never holds it up or makes it fail. If some can't be saved, the page says how many are missing since the last start.
- The setup command asks whether a profile should **replace** the general one in that project or be **added** beside it. Replacing is the default, because otherwise the project keeps every account in the general profile.

#### Look

Technical, minimal and compact. It's made for a desktop, and on a phone it only has to work. Dark and light follow the system, with no switch for it.

**What a page shows**

- Nothing is shown unless it helps you notice a problem or do something. No welcome text, no icon that repeats its label, no sign that all is well.
- One profile at a time. A table that would be mostly blank cells is the wrong table.
- Things open where they are, not in a second panel next to the list. A login opens to its tools.
- Logins with a problem come first, then by name. The switches of two logins on one server stay in the order of their names.
- A login's account is always visible, most of all when the login has a problem.

**How it lines up**

- No box inside a box. Things are kept apart by space first, then by a line, then by a box.
- Columns start at the same place in every row, and text in a row sits on one baseline.
- Two logins on one server share one list of tools, with a column of switches for each.
- A login's problem has a line of its own, right below the login: the sign, the word, the sentence, and the button if one solves it.
- A switch comes before its tool's name, and is closer to it than to any other name.
- Tools are grouped as Read, Change, and Delete or overwrite, which is all that MCP's labels tell apart. A tool without labels counts as Delete or overwrite, because that is what MCP assumes. Each group starts at the top of a column, with a thin line before it.
- Tools fill as many columns as fit without cutting off a name. A column that doesn't make the list shorter is left out.
- In a window too narrow for the table, a login takes two lines: its name, then its account and how many tools are on in each group. A problem still comes below them.
- Turning a whole group on or off is in the login's menu, so nobody mistakes it for one tool's switch.

**Sizes, colors and fonts**

These are where a page starts, not something to match to the pixel.

| Thing | Value |
|---|---|
| Text | Barlow Semi Condensed, 14 px on a 20 px line. Hints 13 px, page titles 18 px |
| URLs and tool names | JetBrains Mono, 12 px, and nothing else uses it |
| Rows | 32 px, a tool's row 24 px, the header 44 px |
| Buttons and inputs | 28 px, inside a row 22 px, larger on a touch screen |
| Corners | Rounded: 10 px on a panel, 6 px on a button or input |
| Background | `#080b0d`, light `#e3e9eb` |
| On, or live | Teal `#5ff0d0`, light `#00745d`. Dimmed when it's on but the login has a problem |
| A problem | Amber `#ffb03a`, light `#7d5300`, always with a sign, and with a word wherever there's room. In the menu and on a tab, the words are only read out |

At most one filled button per problem or form.

## Running it

Four containers under Compose, the same on every host:

```mermaid
flowchart LR
  subgraph host["Any host with Docker"]
    D["dashboard: serves the pages, forwards the rest"]
    B["backend: profiles, sign-ins, tool calls"]
    DB[("postgres: only the backend reaches it")]
    F["localhost: passes requests on, and nothing else"]
    D --> B --> DB
    B --> F
  end
  Br["Your browser"] --> D
  Ap["Apps"] --> B
  B --> R["MCP servers"]
  F --> L["Servers on the host's own localhost"]
```

Postgres is on its own isolated network. `localhost` runs the backend's image with another command. The backend runs as an unused user number, and no other user of the host can read its key.

Two more containers do one job at every start and then end:

- **The first makes the key and the database's passwords,** as files that never appear in a log or a setting. It never replaces one. If the database is there and one of them is missing, it makes nothing, says so in its log, and nothing else starts, because a new key can't open the saved logins.
- **The second gives the backend a database user of its own,** which owns the app's tables and can't run programs or change other users.

### On your own computer

`docker compose up -d` builds and starts everything. It needs Docker and nothing else, neither a script nor a setting. Whichever engine `docker` points to is used. The one-time code for the first visit is in the backend's log.

| Address | What it serves |
|---|---|
| `http://localhost:8800` | Dashboard, app approval page, and the page that servers send you back to |
| `http://localhost:8801` | Profile URLs, and the parts of sign-in that apps call |

- Only this computer can reach the two addresses.
- An optional `.env` file next to `compose.yaml` changes the ports.
- The database, the key and the passwords are in Docker volumes, the key in one of its own. Only a command that deletes volumes deletes them. Another engine has volumes of its own, so there the app starts empty.
- To update, get the newer version and run the same command. It builds what changed, and it fails if that can't be built or the new backend doesn't come up. A release can need one more step, which its notes give. That step keeps the data from before until you delete it.
- **Stopping and updating let running calls finish,** for up to seven seconds. A call that takes longer ends with a message that its result isn't known, and its server is told to stop it. One that waits for your answer to a prompt ends at once, because the answer couldn't arrive anymore. When nothing runs, the app stops within two seconds, also with apps connected.
- A second copy with test servers and made-up accounts starts the same way, from a Compose file of its own. It has its own name, ports and volumes, so it can run beside the real one.
- **Servers on this computer** work by their `localhost` address, also one that only this computer can reach. Inside a container, `localhost` means the container. So the backend hands such requests, address unchanged, to a small forwarder in the computer's own network.
  - The forwarder has no key, no password, no database and no port. The backend reaches it through a Unix socket in a volume that only those two share.
  - It passes on only to this computer's `localhost` and refuses every other address. Only a login whose address you typed as `localhost` gets there.
  - It needs no setting. For each request it tries `127.0.0.1`, then `[::1]`, then `host.docker.internal`, and uses the first that takes the connection. Nothing is sent before that, so no call runs twice. Where Docker runs in a virtual machine, as on a Mac, the first two are that machine, and the third is the computer around it.
  - So on a Mac, a port that the virtual machine uses itself hides the same port of the Mac, such as 22.
  - If nothing answers, the message says at which port. It also says to check that the server is running, and that it listens on `127.0.0.1` and not only on `[::1]`. On a Mac, one that listens only on `[::1]` can't be reached.
  - It's tested on Linux with Docker, also with a server that listens only on `[::1]`. Prototypes worked with rootless Docker and rootless Podman too. **Nothing was tried on a Mac.**
- `127.0.0.1` and `[::1]` count as `localhost`, also where a server on the same port names itself in its sign-in information. Any other number or name that only means "this computer", such as `0.0.0.0`, `127.8.9.1` or `notes.localhost`, is refused, and the message says to use `localhost`. `https://localhost` and the proxy's own two addresses are refused too. The address that this computer has in your network works like any other server's.
- The proxy refuses addresses that no MCP server should have, such as link-local ones like `169.254.1.1`, and the message says so. This doesn't apply to `host.docker.internal` and `host.containers.internal`, the names that Docker and Podman give the computer itself.

### On any other host

It's the same app and the same four containers. What it adds is an address that your other devices can reach, and only those: keep it inside a private network, because this version isn't made for the public internet. The address needs HTTPS, from whatever you already use for it, such as a reverse proxy in that network.

| Address | What it serves |
|---|---|
| The host's HTTPS name | Profile URLs, and the parts of sign-in that apps call |
| Same name, port `8443` | Dashboard, app approval page, and the callback from servers |

- `.env` holds the public address, the dashboard's public port and the two ports that HTTPS forwards to.
- Only the host itself can reach those two. Choose them below 1024, such as `881` for apps and `880` for the dashboard: an ordinary user of the host can't take ports that low while the proxy is stopped.
- `localhost` means the machine that the proxy runs on, so a server on another machine needs an address of its own. Anyone who reaches a server without a key can use it, so keep such a server private.

### Updates and backups

- Merging never changes a running app. You update it yourself. If the new version isn't healthy, the one before starts again with the same data.
- Database changes only add, so the previous version still starts.
- **Backups:** one command makes an encrypted copy of the database, the key and the passwords, and another restores it, also on a different host. Only you hold what opens it, and it isn't kept on the machine that makes the backup. A restore is tested before you rely on it.

## Safety

- The dashboard has one password, set with a one-time code from the backend's log. A command resets it. After five wrong ones within a minute, it takes none until that minute is over. A browser stays signed in until it goes unused for 30 days.
- Stored credentials are encrypted before they reach Postgres. The key is a file outside it. If the key doesn't fit the database, the backend doesn't start and its log says so.
- App tokens and keys are stored only as hashes.
- Unknown web origins and host names are rejected.
- Keys in URLs are kept out of logs and the proxy's own errors. What happens when a server repeats one is under [Connecting apps](#connecting-apps). Of a saved server's address, the dashboard shows only the part up to the port, because a key can be in the rest.
- The app has no demo mode and no built-in password.
- The dashboard's session is a secret that its own page keeps and sends, not a cookie. A browser sends a cookie to every port of `localhost`, so any other program there could collect it.
- What a server says about its sign-in can't lead the proxy or your browser to `localhost` or into your home network, unless the server is there itself. Sign-in pages open only over `https`, or on the server's own host.
- Whoever takes over the backend can reach every web server on this computer's `localhost` through the forwarder. The security review looks at that part again.
- **What this can't stop:** anyone with administrator or Docker access to the machine can read everything. On your own computer, so can any program that runs as you. An app that can run commands could answer its own prompt. Only a switched-off tool stops that.
- **Instructions hidden in what a tool returns,** such as an email or a web page, can try to make a model act, also from another account. Every tool starts switched on, so they can reach the ones that send, change or delete something too. A tool that a server adds later is on at once, also for apps you approved before. The proxy can't tell such a call from one you wanted. What limits this is an app or a server that asks you before a call, and a profile with only the logins and tools that its work needs.

## Testing

The main risk is a call that goes through the wrong login while everything looks fine. So the test servers are the judge, not the proxy.

- **Each test server keeps its own record of which account every call used.** Tests compare against that record, never only against what the proxy or an app reports. Claude Code can report success after a wrong-login call, or with a wrong key.
- **Test servers are written in TypeScript with a different MCP library,** so a bug in the proxy's library can't hide in both.
- **Every rule about logins, access or routing has a test with random input,** because fixed input can be answered with fixed output.
- **Tests that many calls at once depend on run them at once.** One call after another never showed a mix-up that only happens under load.
- **The same code gets the same result.** Tool and image versions are pinned, tests use a clock they control, and a scripted stand-in plays the model. Random tests use a fixed seed on pull requests and new seeds on `main`, so an old rare bug doesn't block an unrelated change. A seed that failed is kept as a permanent case.
- **Tests start what they need themselves,** such as Postgres and the test servers, so plain `cargo test` works everywhere. Example tests use the app from outside, so they build before its code exists.
- **A test that something doesn't happen first shows that the app works.** Otherwise it passes when nothing runs.
- **The clock tests can move is left out of release builds.** Tests set a password on the normal first-visit screen.
- **Each fake credential contains a marker.** A search of logs, pages, replies and the database must find none.
- **Bugs are planted on purpose,** such as a connection shared by two logins or a skipped key check. Every one must turn a check red.
- **Database checks run against a live database,** because the copies `sqlx` saves for building offline still pass after a column is gone.
- **Every bug found becomes a permanent test before its fix merges.**
- **Tests with a real model report and don't block.** The exception is a call from the wrong login, which stops everything.
- **The whole app is tested too:** with real Claude Code and Codex, a real browser, the [official MCP tests](https://github.com/modelcontextprotocol/conformance) on old and new versions, and an ARM build before a release. Each joins `.github/pipeline/checks.json` with the milestone that first needs it.

## Uses

| # | You do this | It works when | Proven by |
|---|---|---|---|
| 1 | Paste any MCP server's URL | Its tools appear and can be called, with no change to the proxy | Test servers, one replaying a real server's public tool list |
| 2 | Sign in the way that server needs | All four sign-in types work | A real call after each type, through a real browser |
| 3 | Use two logins to one server in one request | Results are labeled by login, and each call uses the right one | The record shows each account once |
| 4 | Make a profile for a project | That project sees only the logins you picked | A call to a login outside the profile is refused |
| 5 | Add a profile to Claude Code, Codex or another app | It needs only a URL and one browser sign-in, and no server asks you again | Both apps call a tool, and still can after their tokens expire |
| 6 | Turn on only some of a server's tools | The app sees those and no others | Calls to the rest are refused |
| 7 | Call a tool that asks for approval | Only the app that made the call is asked, and nothing happens until you approve | Accepted, declined and ignored prompts, with two apps connected, on each pair of versions |
| 8 | Add a server that runs on your own computer | It works like any other server | Test servers on `localhost`, with and without a key, also from inside the container |
| 9 | Put servers on old and new MCP versions in one profile | Tools from both work | One test server of each kind |
| 10 | A login expires or is revoked | Only its tools fail, and the message says to sign in again. The rest keeps working | Many calls at the moment it expires cause one refresh |
| 11 | A server is down | The message says it can't be reached, not that you need to sign in | A test server that stops, stalls and cuts off |
| 12 | The machine restarts | Every login works with no new sign-in | Every container killed and restarted, once with a wrong clock |
| 13 | Turn a tool off while an app is still open | The call is refused, even if the app still shows the tool | It never reaches the record |
| 14 | A server adds a tool or changes what one says | A new tool works at once, one you turned off stays off, and apps get what the server says now | A test server that does both |
| 15 | Several apps make many calls at once | Every call uses the right login | Every call is in the record once, from the right login |

Also needed before v1 is done: a restore into an empty copy, an update and rollback with data in place, and refusal of a wrong password, a removed app and another profile's token.

## Roadmap

Each milestone ends with something you can try. They are built in this order.

| Milestone | What gets built | Uses it proves |
|---|---|---|
| Every call uses the right account | One test server with two accounts, and a very thin proxy: backend, Postgres, one profile with two fixed-key logins and one key for the app. Tests put the logins in the database. One command starts everything with a test server and made-up logins. It isn't part of the app | The core of 3 and 15 |
| Add servers on a dashboard | One plain page: set the password, make a profile and add a server by its URL | 1, for open servers |
| Sign in to any server, with several accounts | The first version for real accounts. One command that starts the app and keeps its data. App sign-in through the browser, and approval prompts from servers on the new version. Tool switches, then servers on `localhost` and fixed keys, then automatic sign-in and your own client ID, with several logins per server. The whole app gets a security review before real logins go in | 1 to 6, 8, 10 to 13 and 15, and 7 for that version |
| Keep working when servers change or fail | Servers on old MCP versions, with their prompts. Calls that go silent, are cancelled or are cut off by a restart. Repairs for a login whose account, permissions or client ID changed. The list of calls, with a sign for each that went wrong | 7 on every version, 9 and 14 |
| A complete dashboard | What's left of the screens above, such as Activity's filters and copying an app's setup | 1 to 4 and 6, start to finish |
| Run it on any host, with backups | A public address over HTTPS, a practiced update and rollback, an encrypted backup and a tested restore | All 15 |

Real logins come as early as they safely can, because two accounts on one server is the main use. The tool switches come before them, so you can turn off what no app should do with a real account.

## Examples

The maintainer approves each milestone's examples before it's built. Each one becomes a test with the name shown, written before the code by a different agent than the one that builds it. Tests still on the not-built-yet list have no code yet.

### Every call uses the right account

`work` and `home` are two made-up accounts on a test server.

| Test | When | Then |
|---|---|---|
| `each_login_gets_its_own_call` | I ask Claude Code for something from my work login and my home login | the test server's record shows one call from each |
| `many_calls_at_once` | Several apps make hundreds of calls at once | every call arrives once, from the right login |
| `a_mixup_is_noticed` | Someone plants a bug that mixes up the two logins | the tests turn red, even though Claude Code says all went well |
| `logins_survive_a_restart` | I restart everything | both logins still work |
| `a_wrong_key_is_refused` | An app uses a wrong key, or none | it's refused, and nothing reaches the test server |
| `a_login_outside_the_profile_is_refused` | An app calls a login that isn't in its profile | it's refused, and nothing reaches the test server |
| `login_keys_stay_secret` | I make a call that uses a login's key, then search the database and the logs for that key | the call worked, and I find nothing |

### Add servers on a dashboard

All of them use made-up test servers.

**The dashboard**

| Test | Example |
|---|---|
| `the_first_visit_sets_the_password` | The first time I open it, it asks for a one-time code from the log and a new password. The code works once. |
| `the_dashboard_needs_the_password` | Someone without the password sees nothing and can change nothing. |
| `a_server_is_added_by_its_url` | I paste a server's URL, name it and pick a profile. Apps on that profile can use its tools. |
| `a_server_that_cant_be_used_says_why` | If the URL is wrong or leads to something that isn't an MCP server, it isn't added, and the page says why. |

**Connecting apps**

| Test | Example |
|---|---|
| `an_app_signs_in_through_the_browser` | I add a profile's URL to Claude Code or Codex. My browser opens, I approve, and it works, with no key to copy. |
| `an_app_stays_signed_in` | After an hour or a restart, the app still works without signing in again. |
| `an_app_only_gets_its_profile` | If an app tries a profile I didn't approve it for, it's refused, and nothing reaches the server. |
| `a_removed_app_is_cut_off` | When I remove an app, its next call is refused. My other apps keep working. |

**Tools that ask for approval**

| Test | Example |
|---|---|
| `a_prompt_waits_for_my_answer` | Only the app that made the call asks me. It says which login, and it runs only after I approve. |
| `a_declined_prompt_does_nothing` | If I decline or never answer, nothing happens on the server. |

### Sign in to any server, with several accounts

All of them use made-up servers and accounts, and `work` and `home` are two accounts on one server. The server's own record decides what really happened. They come in five groups, built in this order.

**An app gets in**

| Test | Example |
|---|---|
| `an_app_has_the_name_i_gave_it` | I approve Claude Code twice, as "laptop" and "desk". The dashboard shows both names, and removing one leaves the other working. |
| `other_local_pages_cant_use_the_dashboard` | I open the page of another program on my computer while I'm signed in to the dashboard. Nothing that my browser sends it there opens the dashboard. |

**Tools under control**

| Test | Example |
|---|---|
| `a_profile_shows_only_its_logins` | A profile with only `work` never shows `home`'s tools, and a call to one is refused. |
| `every_tool_is_on_at_first` | I add a login to a profile. All its tools are on, whatever the server says about them. Apps see them, and calls to them reach the server. |
| `a_switch_works_at_once` | I turn a tool off while an app is open. Its next call is refused, although the app still shows the tool. |
| `a_switch_is_for_one_profile` | I turn a tool off in one profile. It stays on in the others. |
| `a_new_tool_starts_on` | The server adds a tool later, even one that deletes. It's on in every profile with that login. |
| `a_switch_stays_as_i_left_it` | I turn one tool off and leave another on. The server then changes what it says about both, or removes them and brings them back. The first stays off, and the second stays on. |
| `one_slow_server_holds_up_nobody` | One server stops answering. Apps still get their tool list at once, and calls to the others work. That's also true if this server never answered before. |

**`localhost` and keys**

| Test | Example |
|---|---|
| `a_localhost_server_works` | I add a server by its `localhost` address. It works like any other, with or without a key. |
| `a_key_signs_me_in` | A server that wants a key takes it in the form. The key is never shown again. |
| `a_deleted_login_is_gone` | I delete a login. Every profile loses it, its next call is refused, and its key or access is no longer in the database. |
| `a_server_thats_down_isnt_a_lost_login` | The server is off for a while. The message says it can't be reached, not that I should sign in. When it's back, it works by itself. |

**Signing in on the server's page**

| Test | Example |
|---|---|
| `i_sign_in_on_the_servers_page` | I paste a server's address and press the button. Its own page opens, I pick my work account, and I see that name before anything is saved. After I keep it, apps can use it. |
| `two_accounts_on_one_server` | I add `work` and `home` from the same server. A call to each reaches the server once, from that account. |
| `the_wrong_account_is_refused` | I sign in to `work` again but pick my home account. It's refused, and `work` keeps working as before. |
| `an_unknown_account_asks_me` | A server can't say who signed in. I'm told so, with the logins I already have there, and nothing is saved until I confirm. |
| `the_same_account_twice_is_noticed` | I add `home` while my browser is still signed in at the server as my work account. The proxy says that `work` already uses this account, and saves nothing. |
| `my_own_client_id_signs_me_in` | A server that wants a client ID of my own shows me the address to enter there, and then I sign in as usual. |
| `leaving_the_sign_in_saves_nothing` | I close the server's page, or say no there. No login is added, and I can start again. |
| `access_renews_itself` | After the access has run out, many calls at once all work, and the server was asked for new access once. |
| `a_restart_keeps_me_signed_in` | I restart everything after the access has run out. Both accounts still work, and I don't sign in again. |
| `an_ended_login_says_so` | The server ends my work account's access. The app hears that `work` needs a new sign-in, the dashboard shows the button, and `home` keeps working. After I sign in again, `work` works. |
| `a_server_elsewhere_cant_reach_my_computer` | A server on the internet tries to send the proxy to a `localhost` address, or to one in my home network, by name or by number. Nothing there is asked. |

**Everything together**

| Test | Example |
|---|---|
| `no_call_ever_uses_another_account` | Several apps make hundreds of calls through several accounts while access runs out, logins get renewed and switches change. Every call in the record comes from the account that was named, and no call arrives twice. |
| `nothing_secret_is_left_lying_around` | After all of this I search the logs, the pages, the answers and the database for the keys, the access and the client secrets. I find none. |

### Keep working when servers change or fail

All of them use made-up servers and accounts. The server's own record decides what really happened.

**Old and new servers**

| Test | Example |
|---|---|
| `an_old_server_can_be_added` | I add a server that knows only an old MCP version. It can be added and its tools work, whether it refuses the new version, says nothing or sends an empty answer. |
| `old_and_new_servers_share_a_profile` | One profile has an old and a new server. An app that I open then uses the old version and the tools of both. An app that was open before I added the old one keeps working with the tools it had. |
| `an_old_servers_question_reaches_me` | A tool on an old server asks for approval. The question names the login, and the tool does it only after I approve. If I decline or never answer, nothing happens. |
| `two_apps_never_get_each_others_questions` | Two apps, and two windows of one app, call the same login on an old server at the same moment. Each one shows only the question of its own call, and my answer in one never approves the other. |

**Calls that don't end well**

| Test | Example |
|---|---|
| `a_stopped_call_stops_at_the_server` | I stop a call in my app. The server hears that, and my other calls go on. |
| `a_long_call_can_take_its_time` | A call takes ten minutes, and the server reports its progress. The app gets the progress and the result. |
| `a_silent_call_ends` | A tool says nothing for four minutes. The call ends and says that its result isn't known, and the record shows it once. The login isn't marked if its server still answers. The time I take to answer a question doesn't count. |
| `a_restart_lets_calls_finish` | I stop the app while a short call is running, one to a server elsewhere and one to a `localhost` server. Both still get their answers. A call that takes longer ends with a message that its result isn't known. When nothing is running, it stops within two seconds, even with apps connected. |
| `an_answer_over_the_limit_ends_only_its_call` | A server sends an answer that's larger than the limit. The call ends with a message that names the login and the limit. My other calls go on. |
| `a_server_that_falls_asleep_comes_back` | A server's computer falls asleep during a call. The call ends with a message, and the login shows "Can't reach", because the server doesn't answer anything else either. My other logins keep working. When the computer wakes up, so does the login. |

**Logins that need a repair**

| Test | Example |
|---|---|
| `a_renamed_account_asks_me` | A server moves to another sign-in server, which numbers its accounts anew. When I sign in again, I see the account and am asked if it's the same one. If I leave, the login stays as it was. If I keep it, the login keeps its profiles and switches. |
| `a_logins_permissions_can_change` | A server refuses one of the permissions that a login asks for. I take it out and sign in again, and the login keeps its profiles and switches. |
| `a_shared_client_id_is_corrected_once` | Two logins share a client ID of my own, and its secret changes at the server. I correct the secret on one of them, and both work again. If I enter another ID instead, only that login changes. |

**What went wrong is easy to see**

| Test | Example |
|---|---|
| `a_login_refused_for_a_moment_comes_back` | A server refuses my key when it's asked for its tools. The login shows "Needs sign-in" before any app calls it. Once the server takes the key again, that goes away by itself. If a call was refused, it stays until a call works. |
| `a_failed_call_is_on_the_dashboard` | Calls fail in each of these ways: silence, a broken connection, a server that's off, an answer that can't be used, a login with too little access, an app that can't show a new server's question, and one that never answers it. Each has a row with its time, app, login and tool, and says "Not done" or "Not known". The server's record agrees with that word. The menu shows how many there are since I last looked. |
| `a_call_lost_in_a_restart_is_on_the_dashboard` | One call is cut short because I stop the app, and another because the app is killed. After the start, both are on the dashboard as "Not known". |
| `ordinary_calls_arent_problems` | A call works, one answers with an error of the tool, I stop one, and I decline one. None has a sign. I see them with "All calls". |

## Stack

- **Backend:** Rust with [rmcp](https://github.com/modelcontextprotocol/rust-sdk) (the official MCP library), axum and sqlx. `rmcp` is pinned exactly.
- **App sign-in is our own code,** only the part of OAuth that MCP apps need. The one library for it is new and hardly used, and a separate sign-in server would add a container and its own accounts. It's easy to get wrong, so it's tested against wrong use of every kind and attacked in the security review.
- Apps register themselves there. MCP calls that way outdated but keeps it for now. Before the proxy goes public, it also needs client ID documents and rate limits.
- **Signing in to servers is our own code too.** `rmcp`'s part for it can't tell a server that's down from one that says no. It gives up on a server at home whose sign-in page is on another port. And it goes on with made-up addresses when a server's sign-in information can't be used. MCP's official client tests check ours.
- **Dashboard:** React, Vite and TypeScript with TanStack Query and Router and Tailwind. API types are generated from the backend.

Columns, routes, modules, the encryption library, log format and other timeouts are the builder's choice.

### Known traps

Found by testing or by reading source in December 2026, with rmcp 3.17.1. Check them again when upgrading.

- `rmcp` replaces per-call `_meta` with the connection's own. Send each app's prompt support through the request options.
- Relay old-style prompts inside the handler of the call that caused them. Forwarding them from the client side mixes up calls.
- A profile offering only the old version must answer `server/discover` with "method not found", or new apps won't fall back. All other requests in the new version still need their answers, or every call of an app that's already open fails.
- A closed stream cancels a call in the new version. In an old one it doesn't, and only a message does.
- An old server's prompt usually arrives on the separate stream, which names no call.
- An open Codex waits five minutes for a call that a restart cut off, unless its question for the rest gets an answer. An empty one makes it ask again.
- If a tool marks parameters with `x-mcp-header`, they must also be sent as headers. `rmcp` does that only after listing tools on the same connection.
- Safari is reported to drop a `Secure` cookie from plain `http://localhost`.
- Some apps only sign in if every sign-in address starts like the profile's. So the approval page has one there too, which leads on to the dashboard.
- Advertise `iss` support, or Codex refuses an approval page on another port.
- `cargo test` reports success when it finds no tests. `cargo nextest` fails.
- Claude Code cancels approval prompts when nobody is there. A test-only `Elicitation` hook can answer them.

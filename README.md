<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/logo-dark.svg">
    <img src="docs/images/logo-light.svg" alt="MCP Trunk" height="44">
  </picture>
</h1>

<p align="center">One place for all your MCP servers and their logins.</p>

Claude Code, Codex and other AI apps each keep their own list of MCP servers. With MCP Trunk you set the servers up once, group them into profiles, and give each app the profile it should have. It runs on your own machine.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/how-it-works-dark.svg">
    <img src="docs/images/how-it-works-light.svg" width="560" alt="Claude Code and Codex connect to the profile general, which has calendar, notes and mail. Any other MCP app connects to the profile work, which has mail and tickets.">
  </picture>
</p>

> [!NOTE]
> This is an early version for one user. For now it works with servers that have a URL. See [what works](#what-works).

## Quick start

You need [Docker](https://docs.docker.com/get-started/get-docker/) with Compose 2.39 or newer.

```sh
git clone https://github.com/gusmcgee/mcp-trunk.git
cd mcp-trunk
git checkout $(git describe --tags --abbrev=0)
docker compose up -d
```

The third line picks the newest [release](https://github.com/gusmcgee/mcp-trunk/releases), whose notes say what works and what to know first. The first start takes a few minutes. Then `docker compose logs backend` shows a one-time code.

1. Open `http://localhost:8800` and set a password with that code.
2. Make a profile, press "New login" and paste a server's URL. If it needs a login, you sign in on the server's own page or enter a key. If you don't have a server, [try it with test servers](docs/running.md#trying-it-with-test-servers). All its tools start switched on, also those that send or delete something. Switch off the ones your apps shouldn't use.
3. Copy the profile's URL and add it to your app.

   Claude Code, where you then run `/mcp` to sign in:

   ```sh
   claude mcp add --scope user --transport http my-servers PROFILE_URL
   ```

   Codex, which signs in right away:

   ```sh
   codex mcp add my-servers --url PROFILE_URL
   ```

4. Approve the app in the browser window that opens. It can now use the tools that are switched on in that profile. When you add another login later, open the app again to use it.

<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/dashboard-dark.png">
    <img src="docs/images/dashboard-light.png" alt="The dashboard, showing the profile general with its four logins, the two apps that use it, the URL to copy, and a switch for every tool of two mail logins.">
  </picture>
</p>

[Running it](docs/running.md) covers updates, other ports and a forgotten password.

## How it works

Your app talks only to MCP Trunk, which checks every call against the app's profile and passes it on. If a server asks for your approval, the question goes to the app that made the call.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/a-call-dark.svg">
    <img src="docs/images/a-call-light.svg" width="560" alt="Your app calls a tool, and MCP Trunk passes the call to the server. The server needs approval, so MCP Trunk asks you in your app. You approve, the server gets the approval, and the result comes back to your app.">
  </picture>
</p>

The backend is written in Rust, the dashboard in React, and the data is in Postgres. The [design](docs/design.md) explains the rest, including [what keeps it safe](docs/design.md#safety) and what it can't stop.

## What works

- [x] Profiles, and servers that need no login, take a key or have a sign-in page
- [x] Browser sign-in for apps, and removing one app without touching the others
- [x] Approval prompts from servers on the newest MCP version, also in older apps
- [x] Logins to servers, with several accounts on one server
- [x] A switch for every tool
- [x] Servers on `localhost`
- [ ] Approval prompts from servers on older MCP versions
- [ ] Access from your other devices, and backups

The [milestones](https://github.com/gusmcgee/mcp-trunk/milestones) show what is being built now.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)

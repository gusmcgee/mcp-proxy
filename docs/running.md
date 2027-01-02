# Running MCP Trunk

Run these in the folder with `compose.yaml`. They need Compose 2.39 or newer, which `docker compose version` shows. Compose 2.37 and 2.38 have a bug: after an update they keep the old version running.

| To | Do |
|---|---|
| start it | `docker compose up -d` |
| see the one-time code for the first password | `docker compose logs backend` |
| see which part isn't running | `docker compose ps --all`, then `docker compose logs` and the part's name for the reason |
| stop it | `docker compose stop` |
| update it | Read the notes of each [release](https://github.com/gusmcgee/mcp-trunk/releases) since yours, because one can need more than this. Then `git fetch`, `git checkout` with the newest release's tag, such as `git checkout v0.2.0`, and `docker compose up -d`. It builds the new version first, so the app is only gone for some seconds |

In the list of parts, `secrets` and `database-user` do one job and end, so `Exited (0)` is right for them.

The dashboard is at `http://localhost:8800`, and only your own computer can reach it. The app comes back by itself when Docker starts, so let Docker start when you sign in to your computer. Any engine that `docker compose` can use should work.

## Other ports

Put them in a file `.env` next to `compose.yaml`, then start the app again. Your apps then need the new address. Another `DASHBOARD_PORT` also changes the callback address, so enter the new one wherever you made a client ID.

```sh
DASHBOARD_PORT=9000
APP_PORT=9001
```

## Servers on your own computer

Add one by the address it has on your computer, such as `http://localhost:3000/mcp`. It works even if only your computer can reach it. On a Mac, the server has to listen on `127.0.0.1`, because one that listens only on `[::1]` can't be reached there. With rootless Docker, such servers need version 29.5 or newer.

## Large answers

An answer of a server, or what an app sends to it, can have up to 16 MB. A server's list of tools can have up to 2 MB on 64 pages.

## Your data

Nothing above deletes your data. It's in three Docker volumes: `mcp-trunk_postgres` has the database, `mcp-trunk_key` the key that opens its logins, and `mcp-trunk_passwords` the database's passwords. Without the key the logins can't be opened. So if it's gone and the database isn't, the app doesn't start, and `docker compose logs secrets` says why.

Each Docker engine has volumes of its own. If you switch to another one, the app starts empty there, and your data is still in the first.

## A forgotten password

This prints a new one-time code to set another password with, and signs every browser out. Your apps stay connected.

```sh
docker compose exec backend backend reset-password
```

## Beginning from nothing

This deletes everything, and nothing brings the logins back. It's also the way out if the very first start was interrupted and the database doesn't come up.

```sh
docker compose down
docker volume rm mcp-trunk_postgres mcp-trunk_key mcp-trunk_passwords mcp-trunk_localhost
```

## Trying it with test servers

This starts a second copy of the app with test servers and two made-up accounts, `work` and `home`. It can run beside the real one and has its own data:

```sh
docker compose -f test-servers/try.yaml up -d
docker compose -f test-servers/try.yaml logs backend
```

The second command shows the one-time code for its dashboard, `http://localhost:8810`. A test server to add there is `http://open-server:8000/mcp`.

The two accounts are in a profile. This connects Claude Code to it:

```sh
claude mcp add --transport http mcp-trunk-try http://localhost:8811/p/try/mcp --header "Authorization: Bearer made-up-key-app"
```

It uses a ready-made key, so the dashboard goes on saying "No apps yet".

Ask Claude Code to send one message from work and one from home. `http://localhost:8812/record` shows which account each of them really used.

Two more test servers have a page to sign in on. Add them under "New login". On both pages the password is `made-up-key-password`, and the accounts are `work` and `home`:

| Address | What it's like |
|---|---|
| `http://localhost:8814/mcp` | Says who signed in, and asks which account you want each time |
| `http://localhost:8816/mcp` | Wants a client ID of your own, and can't say who signed in. It hands over the same account again until you open `http://localhost:8817/sign-out` |

For the second one, this makes the client ID `made-by-hand` with the secret `made-up-key-client-secret`:

```sh
curl http://localhost:8816/enter-app --data '{"id": "made-by-hand", "secret": "made-up-key-client-secret", "callback": "http://localhost:8810/signed-in"}'
```

Both forget all of this when they stop, so you then sign in again. `http://localhost:8814/record` and `http://localhost:8816/record` show which account each call used.

If something doesn't work, `docker compose -f test-servers/try.yaml ps --all` shows which part doesn't run, and `logs` in place of `ps --all` shows why. `Exited (0)` is right for `secrets`, `database-user` and `seed`. If you can't tell, delete the copy and start it again.

To delete the copy and its data:

```sh
docker compose -f test-servers/try.yaml down
docker volume rm mcp-trunk-try_postgres mcp-trunk-try_key mcp-trunk-try_passwords mcp-trunk-try_localhost
```

The images and Docker's build cache stay, up to about 4.5 GB, so the next start takes seconds. This frees most of it. It also empties the build cache of your other projects, so their next build takes longer:

```sh
docker image rm mcp-trunk-try-backend mcp-trunk-try-seed mcp-trunk-try-dashboard mcp-trunk-try-localhost mcp-trunk-try-test-server
docker builder prune --all
```

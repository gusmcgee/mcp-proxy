# Running mcp-proxy

Run these in the folder with `compose.yaml`. They need Compose 2.39 or newer, which `docker compose version` shows. Compose 2.37 and 2.38 have a bug: after an update they keep the old version running.

| To | Do |
|---|---|
| start it | `docker compose up -d` |
| see the one-time code for the first password | `docker compose logs backend` |
| see which part isn't running | `docker compose ps --all`, then `docker compose logs` and the part's name for the reason |
| stop it | `docker compose stop` |
| update it | `git fetch`, then `git checkout` with the tag of the newest [release](https://github.com/gusmcgee/mcp-proxy/releases), such as `git checkout v0.2.0`, then `docker compose up -d`. It builds the new version first, so the app is only gone for some seconds |

In the list of parts, `secrets` and `database-user` do one job and end, so `Exited (0)` is right for them.

The dashboard is at `http://localhost:8800`, and only your own computer can reach it. The app comes back by itself when Docker starts, so let Docker start when you sign in to your computer. Any engine that `docker compose` can use should work.

## Other ports

Put them in a file `.env` next to `compose.yaml`, then start the app again. Your apps then need the new address.

```sh
DASHBOARD_PORT=9000
APP_PORT=9001
```

## Servers on your own computer

Add one by the address it has on your computer, such as `http://localhost:3000/mcp`. It works even if only your computer can reach it. On a Mac, the server has to listen on `127.0.0.1`, because one that listens only on `[::1]` can't be reached there.

## Your data

Nothing above deletes your data. It's in three Docker volumes: `mcp-proxy_postgres` has the database, `mcp-proxy_key` the key that opens its logins, and `mcp-proxy_passwords` the database's passwords. Without the key the logins can't be opened. So if it's gone and the database isn't, the app doesn't start, and `docker compose logs secrets` says why.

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
docker volume rm mcp-proxy_postgres mcp-proxy_key mcp-proxy_passwords mcp-proxy_localhost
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
claude mcp add --transport http mcp-proxy-try http://localhost:8811/p/try/mcp --header "Authorization: Bearer made-up-key-app"
```

Ask Claude Code to send one message from work and one from home. `http://localhost:8812/record` shows which account each of them really used.

If something doesn't work, `docker compose -f test-servers/try.yaml ps --all` shows which part doesn't run, and `logs` in place of `ps --all` shows why. `Exited (0)` is right for `secrets`, `database-user` and `seed`. If you can't tell, delete the copy and start it again.

To delete the copy and its data:

```sh
docker compose -f test-servers/try.yaml down
docker volume rm mcp-proxy-try_postgres mcp-proxy-try_key mcp-proxy-try_passwords mcp-proxy-try_localhost
```

The images and Docker's build cache stay, up to about 4.5 GB, so the next start takes seconds. This frees most of it. It also empties the build cache of your other projects, so their next build takes longer:

```sh
docker image rm mcp-proxy-try-backend mcp-proxy-try-seed mcp-proxy-try-dashboard mcp-proxy-try-localhost mcp-proxy-try-test-server
docker builder prune --all
```

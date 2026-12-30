# Running mcp-proxy

Run these in the folder with `compose.yaml`.

| To | Do |
|---|---|
| start it | `docker compose up -d` |
| see the one-time code for the first password | `docker compose logs backend` |
| see which part isn't running | `docker compose ps --all`, then `docker compose logs` and the part's name for the reason |
| stop it | `docker compose stop` |
| update it | `git pull`, then `docker compose up -d` |

In the list of parts, `secrets` and `database-user` do one job and end, so `Exited (0)` is right for them.

The dashboard is at `http://localhost:8800`, and only your own computer can reach it. The app comes back by itself when Docker starts, so let Docker start when you sign in to your computer. Any engine that `docker compose` can use should work.

## Other ports

Put them in a file `.env` next to `compose.yaml`, then start the app again. Your apps then need the new address.

```sh
DASHBOARD_PORT=9000
APP_PORT=9001
```

## Your data

The database is in the Docker volume `mcp-proxy_postgres`, and the key that opens its logins is in `mcp-proxy_key`. Without the key the logins can't be opened. If it's gone, the app doesn't start, and `docker compose logs secrets` says why.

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
docker volume rm mcp-proxy_postgres mcp-proxy_key mcp-proxy_passwords
```

## Trying it with test servers

TODO from the merged version

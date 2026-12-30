# Running mcp-proxy

`uv run app.py start` builds and starts the app. It prints the dashboard's address, `http://localhost:8800`, and the first time the one-time code to set its password with. Only your own computer can reach it. It comes back by itself when Docker starts, so let Docker start when you sign in to your computer. Any engine that `docker compose` can use should work.

| To | Do |
|---|---|
| see which part isn't running, and what to do | `uv run app.py check` |
| stop it | `uv run app.py stop` |
| update it | `git pull`, then `uv run app.py start` again. It builds the new version first, so the app is only gone for some seconds |
| use other ports | Change them in `~/.mcp-proxy/settings.json`, then `start`. Apps then need the new address |

## Your data

None of the commands above deletes your data. The database is in the Docker volume `mcp-proxy_postgres`, and the key that opens its logins is in the folder `~/.mcp-proxy`. Keep that folder: without it the logins can't be opened, and `start` refuses to make a new key for them.

## A forgotten password

This prints a new one-time code to set another password with, and signs every browser out. Your apps stay connected.

```sh
docker exec mcp-proxy-backend-1 backend reset-password
```

## Beginning from nothing

This deletes everything. Nothing brings the logins back after it:

```sh
docker rm --force $(docker ps --all --quiet --filter label=com.docker.compose.project=mcp-proxy)
docker volume rm mcp-proxy_postgres
rm -r ~/.mcp-proxy
```

## Trying it with made-up accounts

This starts a second copy of the app with test servers and two made-up accounts, `work` and `home`. It can run beside the real one and never touches it or its data:

```sh
uv run test-servers/try.py start
```

It prints the dashboard's address, the one-time code for its password, and the command that adds the app to Claude Code.

| To | Do |
|---|---|
| see which part isn't running, and what to do | `uv run test-servers/try.py check` |
| stop it and delete its data | `uv run test-servers/try.py stop` |

`stop` keeps the built images and Docker's build cache, up to about 4.5 GB, so the next start takes seconds. This frees most of it. It also empties the build cache of your other projects, so their next build takes longer:

```sh
docker image rm mcp-proxy-try-backend mcp-proxy-try-seed mcp-proxy-try-dashboard mcp-proxy-try-test-server && docker builder prune --all
```

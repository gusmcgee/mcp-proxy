-- The sessions of apps that speak a version from before 2026-07-28, so that a restart ends none of them.
create table app_sessions (
  id text primary key,
  -- The app that opened it. Nobody can use it until that's known.
  caller text,
  -- What the app said about itself at the start.
  state jsonb not null,
  last_used_at timestamptz not null
);

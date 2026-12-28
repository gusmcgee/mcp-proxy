-- The dashboard's password. There's always exactly this one row.
create table dashboard (
  one boolean primary key default true check (one),
  -- SHA-256 of the one-time code that sets the password. It's gone once it was used.
  code bytea,
  -- An Argon2id hash with its settings and salt. Without one, it's the first visit.
  password text
);
insert into dashboard default values;

-- Whoever is signed in.
create table sessions (
  -- SHA-256 of what the cookie holds. That itself isn't stored.
  hash bytea primary key,
  last_used_at timestamptz not null
);

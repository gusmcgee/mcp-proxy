create table logins (
  id bigint generated always as identity primary key,
  label text not null unique check (label ~ '^[a-z0-9_-]{1,16}$' and position('__' in label) = 0),
  url text not null,
  -- A nonce of 24 bytes, then the encrypted key. It only opens for this row's id.
  key_encrypted bytea not null,
  -- Whether the names of its tools were ever saved. A server can have none.
  tools_read boolean not null default false
);

-- Calls are routed by these names, as the server gave them.
create table tools (
  login_id bigint not null references logins on delete cascade,
  name text not null,
  primary key (login_id, name)
);

create table profiles (id text primary key);

create table profile_logins (
  profile_id text not null references profiles on delete cascade,
  login_id bigint not null references logins on delete cascade,
  primary key (profile_id, login_id)
);

create table app_keys (
  -- SHA-256 of the key. The key itself isn't stored.
  hash bytea primary key,
  profile_id text not null references profiles on delete cascade
);

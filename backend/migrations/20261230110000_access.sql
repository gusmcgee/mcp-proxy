-- What apps got by signing in through the browser. One row per approval, so removing an app is deleting its row.
-- Codes and tokens are stored only as SHA-256.
create table app_access (
  id bigint generated always as identity primary key,
  -- Holds what the app said about itself when it registered.
  app_id text not null,
  name text not null,
  profile_id text not null references profiles (id) on delete cascade,
  connected_at timestamptz not null,
  last_used_at timestamptz,
  -- It's over from then on. Soon after the approval, until the app has swapped its code. Each renewal moves it.
  ends_at timestamptz not null,
  -- What the app asked with. It stays after the swap, so that a second use of the code is noticed.
  code_hash bytea not null unique,
  returns_to text not null,
  challenge text not null unique,
  -- The rest is null until the code is swapped.
  -- Of the part that all renewal tokens of this access start with. It finds the row for one that was used long ago.
  family_hash bytea unique,
  renewal_hash bytea,
  -- The last renewal: with which token, and what the new ones were made with. So the same request can get the same
  -- answer again.
  used_renewal_hash bytea,
  salt bytea
);

-- What opens a profile. A renewal leaves the ones before, because the same app may run several times at once.
create table app_tokens (
  hash bytea primary key,
  access_id bigint not null references app_access (id) on delete cascade,
  ends_at timestamptz not null,
  -- From then on, the app has surely got it.
  first_used_at timestamptz
);

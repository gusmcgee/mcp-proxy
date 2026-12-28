-- What people call a profile. One that `seed` made has no name, and shows its ID.
alter table profiles add name text unique;

-- The whole address of a server that was added on the dashboard, encrypted like the key, because it can hold one.
-- `url` then ends at the port. Null for the other logins, whose `url` is whole.
-- A server that needs no sign-in has an empty key, encrypted like the others, so the version before can read its row.
alter table logins add url_encrypted bytea;

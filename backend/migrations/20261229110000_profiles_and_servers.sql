-- What people call a profile. One that `seed` made has no name, and shows its ID.
alter table profiles add name text unique;

-- Null if the server needs no sign-in.
alter table logins alter key_encrypted drop not null;

-- The whole address of the server, encrypted like the key, because it can hold one. `url` keeps only what is shown.
-- SQL can't encrypt, so the backend fills this in for older logins when it starts.
alter table logins add url_encrypted bytea;

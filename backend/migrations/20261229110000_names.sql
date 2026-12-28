-- What people call a profile. One that `seed` made has no name, and shows its ID.
alter table profiles add name text unique;

-- Null if the server needs no sign-in.
alter table logins alter key_encrypted drop not null;

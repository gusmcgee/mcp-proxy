create table key_check (
  one boolean primary key default true check (one),
  encrypted bytea not null
);

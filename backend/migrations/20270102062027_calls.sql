create table calls (
  id bigint generated always as identity primary key,
  began_at timestamptz not null,
  took_ms bigint,
  login_id bigint references logins on delete set null,
  login text not null,
  profile text not null,
  app text not null,
  tool text not null,
  outcome text check (outcome in ('worked', 'asked', 'tool_error', 'stopped', 'not_done', 'not_known')),
  reason text
);
create index on calls (began_at);

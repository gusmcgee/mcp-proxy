alter table tools
  add definition jsonb,
  add effect text not null default 'delete' check (effect in ('read', 'change', 'delete')),
  add listed boolean not null default true;
alter table logins add tools_read_at timestamptz;
alter table profile_logins add started boolean not null default false;
create table tool_switches (
  profile_id text not null,
  login_id bigint not null,
  tool text not null,
  was_read_only boolean not null,
  primary key (profile_id, login_id, tool),
  foreign key (profile_id, login_id) references profile_logins on delete cascade
);

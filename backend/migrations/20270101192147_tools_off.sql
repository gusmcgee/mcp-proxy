create table tools_off (
  profile_id text not null,
  login_id bigint not null,
  tool text not null,
  primary key (profile_id, login_id, tool),
  foreign key (profile_id, login_id) references profile_logins on delete cascade
);
insert into tools_off (profile_id, login_id, tool)
  select profile_id, login_id, name from profile_logins join tools using (login_id)
  where started and not exists (
    select from tool_switches
    where tool_switches.profile_id = profile_logins.profile_id
      and tool_switches.login_id = profile_logins.login_id and tool = name
  );

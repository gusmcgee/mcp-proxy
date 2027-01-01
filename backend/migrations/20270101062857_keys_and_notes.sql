alter table logins
  add key_header text,
  add note text not null default '';

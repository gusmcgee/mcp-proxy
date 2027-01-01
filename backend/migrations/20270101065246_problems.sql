alter table logins
  add problem text check (problem in ('sign_in', 'client_id', 'no_answer')),
  add access_version integer not null default 0;

alter table logins
  add sign_in_encrypted bytea,
  add sign_in_version bigint not null default 0;

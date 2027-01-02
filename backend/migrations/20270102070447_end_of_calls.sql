alter table calls add column ended_at timestamptz;
update calls set ended_at = now() where outcome is not null;

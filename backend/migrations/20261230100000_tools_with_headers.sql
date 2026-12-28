-- Whether the server wants some of the tool's parameters repeated as headers.
-- True for tools that a version without this column saved, until they're listed again, because it didn't look.
alter table tools add wants_headers boolean not null default true;

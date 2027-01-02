import type * as Api from "../src/api.gen";
import type { Login } from "../src/home/logins";

const tools = (effect: Api.Effect, names: string): Api.Tool[] =>
  names.split(" ").map((name) => ({ name, effect, description: `What ${name} does` }));

const MAIL = [
  ...tools("read", "get_draft get_message get_thread list_drafts list_filters list_labels search_threads"),
  ...tools(
    "change",
    "create_draft create_filter create_label forward label_message label_thread reply send_message unmark_message_spam unmark_thread_spam untrash_message untrash_thread update_draft update_label",
  ),
  ...tools(
    "delete",
    "archive_message archive_thread mark_message_spam mark_thread_spam trash_message trash_thread unlabel_message unlabel_thread update_message_labels",
  ),
];
const CALENDAR = [
  ...tools("read", "find_free_time get_event list_calendars list_events search_events"),
  ...tools("change", "create_event invite respond update_event"),
  ...tools("delete", "cancel_event delete_calendar delete_event"),
];

const on = (server: string, tools: Api.Tool[], name: string, rest: Partial<Login> = {}) => ({
  name,
  server,
  tools,
  account: `sam@${name.split("_")[1]}.example`,
  kind: "key" as const,
  own_client: false,
  permissions: [],
  note: "",
  problem: null,
  reason: null,
  tools_from: "2027-01-01T12:03:00Z",
  ...rest,
});
const withIds = (logins: Omit<Login, "id">[]): Login[] => logins.map((login, i) => ({ id: i + 1, ...login }));

export const LOGINS = withIds([
  on("https://mail.example", MAIL, "mail_home", { note: "Family and bills" }),
  on("https://mail.example", MAIL, "mail_work", { note: "Never send from here", problem: "sign_in" }),
  on("https://mail.example", MAIL, "mail_club", { problem: "client_id" }),
  on("https://calendar.example", CALENDAR, "calendar_home"),
  on("https://calendar.example", CALENDAR, "calendar_work", { account: null }),
  on("http://localhost:8931", [], "desktop", { account: null, kind: "open", problem: "no_answer" }),
  on("http://localhost:8931", tools("read", "take_picture"), "desktop_old", { account: null }),
]);

export const login = (name: string) => LOGINS.find((login) => login.name === name)!;

export const inProfile = (name: string, on?: string[]): Api.LoginInProfile => {
  const { id, tools } = login(name);
  const names = tools.map(({ name }) => name);
  return { login: id, tools_off: on ? names.filter((name) => !on.includes(name)) : [] };
};

export const profile = (name: string, logins: Api.LoginInProfile[] = [], apps: Api.ConnectedApp[] = []) => ({
  id: `id-of-${name}`,
  name,
  url: `https://machine.example/p/${name}/mcp`,
  logins,
  apps,
});

export const APP: Api.ConnectedApp = {
  id: "codex",
  name: "Codex",
  connected_at: "2027-01-01T12:00:00Z",
  last_used_at: null,
};
export const OPEN_AGAIN = "Apps that are open now get new logins only after you open them again.";

export const PROFILES = [
  profile(
    "general",
    LOGINS.map(({ name }) => inProfile(name)),
  ),
  profile("work", [inProfile("mail_work", []), inProfile("calendar_work", ["list_events", "create_event"])]),
];

// Written by write-api-types.ts. Don't change it by hand.

export type Address = {
  url: string;
};

export type Answer = {
  approve: boolean;
  name?: string;
  query: string;
};

export type Approval = {
  can_change: Array<string>;
  logins: Array<ProfileLogin>;
  name: string;
  profile: string;
  returns_to: string;
  says: string;
};

export type CallReason = "silent" | "cut_off" | "server_error" | "unusable" | "too_large" | "app_ended" | "unreachable" | "refused" | "more_access" | "cant_show" | "not_supported" | "nobody_answered" | "not_allowed_anymore" | "own_problem";

export type Calls = {
  calls: Array<SavedCall>;
  has_older: boolean;
  missing: number;
  newest_end: string | null;
};

export type CameBack = {
  query: string;
};

export type ChangedLogin = {
  key?: string | null;
  key_header?: string | null;
  note?: string | null;
  url?: string | null;
};

export type Checked = {
  callback: string;
  help: string | null;
  needs: Needs;
  reusable: Array<Reusable>;
  tools: Array<Tool> | null;
  url: string;
  why_no_page: string | null;
};

export type ClientId = {
  from_login: number;
} | {
  id: string;
  secret?: string | null;
};

export type ConnectedApp = {
  connected_at: string;
  id: string;
  last_used_at: string | null;
  name: string;
};

export type Effect = "read" | "change" | "delete";

export type Finished = {
  account: string | null;
  before: string | null;
  is_new: boolean;
  keep: string | null;
  name: string;
  others: Array<string>;
  profiles: Array<string>;
  tools: Array<Tool> | null;
};

export type Kind = "open" | "key" | "sign_in" | "address";

export type Login = {
  account: string | null;
  id: number;
  kind: Kind;
  name: string;
  note: string;
  own_client: boolean;
  permissions: Array<string>;
  problem: LoginProblem | null;
  reason: Reason | null;
  server: string;
  tools: Array<Tool>;
  tools_from: string | null;
};

export type LoginInProfile = {
  login: number;
  tools_off: Array<string>;
};

export type LoginProblem = "sign_in" | "client_id" | "no_answer" | "unusable" | "old_list";

export type LoginsOfProfile = {
  logins: Array<number>;
};

export type Needs = "nothing" | "key" | "browser" | "own_client";

export type NewLogin = {
  key?: string | null;
  key_header?: string | null;
  name: string;
  note: string;
  profiles: Array<string>;
  url: string;
};

export type NewPassword = {
  code: string;
  password: string;
};

export type NewProfile = {
  logins: Array<number>;
  name: string;
};

export type NewSignIn = {
  extra?: string;
  name: string;
  note: string;
  own_client?: ClientId | null;
  profiles: Array<string>;
  scopes?: string;
  url: string;
};

export type News = {
  newest_end: string | null;
  problems: number;
};

export type Next = {
  go: string;
};

export type OutcomeWord = "worked" | "asked" | "tool_error" | "stopped" | "not_done" | "not_known";

export type Profile = {
  apps: Array<ConnectedApp>;
  id: string;
  logins: Array<LoginInProfile>;
  name: string;
  url: string;
};

export type ProfileLogin = {
  account: string | null;
  name: string;
  problem: LoginProblem | null;
};

export type Reason = "server_error" | "nothing_on_localhost" | "forwarder_gone" | "sign_in_silent" | "invalid_certificate" | "bad_address" | "bad_answers" | "leads_elsewhere" | "list_too_long" | "list_needs_access" | "refused_list";

export type Refusal = {
  error: string;
};

export type Reusable = {
  login: number;
  name: string;
};

export type SavedCall = {
  app: string;
  began_at: string;
  id: number;
  login: string;
  login_id: number | null;
  outcome: OutcomeWord;
  profile: string;
  reason: CallReason | null;
  took_ms: number | null;
  tool: string;
};

export type Session = {
  secret: string;
};

export type SignIn = {
  password: string;
};

export type SignInAgain = {
  extra?: string | null;
  own_client?: ClientId | null;
  scopes?: string | null;
};

export type SignInPage = {
  go: string;
};

export type State = {
  state: "first_visit" | "signed_out" | "signed_in";
};

export type Switches = {
  off: Array<string>;
  on: Array<string>;
};

export type Tool = {
  description: string;
  effect: Effect;
  name: string;
};

export type Requests = {
  "GET /api/approval": { answer: Approval };
  "POST /api/approval": { body: Answer; answer: Next };
  "DELETE /api/apps/{id}": { path: { id: string }; answer: undefined };
  "GET /api/calls": { answer: Calls };
  "GET /api/calls/news": { answer: News };
  "GET /api/logins": { answer: Array<Login> };
  "POST /api/logins": { body: NewLogin; answer: Login };
  "POST /api/logins/check": { body: Address; answer: Checked };
  "DELETE /api/logins/{id}": { path: { id: number }; answer: undefined };
  "PATCH /api/logins/{id}": { path: { id: number }; body: ChangedLogin; answer: Login };
  "POST /api/logins/{id}/sign-in": { path: { id: number }; body: SignInAgain; answer: SignInPage };
  "POST /api/password": { body: NewPassword; answer: Session };
  "GET /api/profiles": { answer: Array<Profile> };
  "POST /api/profiles": { body: NewProfile; answer: Profile };
  "PUT /api/profiles/{id}/logins": { path: { id: string }; body: LoginsOfProfile; answer: Profile };
  "PUT /api/profiles/{id}/logins/{login}/tools": { path: { id: string; login: number }; body: Switches; answer: undefined };
  "POST /api/session": { body: SignIn; answer: Session };
  "DELETE /api/session": { answer: undefined };
  "POST /api/sign-ins": { body: NewSignIn; answer: SignInPage };
  "POST /api/sign-ins/finish": { body: CameBack; answer: Finished };
  "POST /api/sign-ins/{id}/keep": { path: { id: string }; answer: Login };
  "GET /api/state": { answer: State };
};

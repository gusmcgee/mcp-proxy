// Written by write-api-types.ts. Don't change it by hand.

export type Answer = {
  approve: boolean;
  name?: string;
  query: string;
};

export type Approval = {
  logins: Array<ProfileLogin>;
  name: string;
  profile: string;
  returns_to: string;
  says: string;
};

export type ConnectedApp = {
  connected_at: string;
  id: string;
  last_used_at: string | null;
  name: string;
};

export type NewPassword = {
  code: string;
  password: string;
};

export type NewProfile = {
  name: string;
};

export type NewServer = {
  name: string;
  profile: string;
  url: string;
};

export type Next = {
  go: string;
};

export type Profile = {
  apps: Array<ConnectedApp>;
  id: string;
  name: string;
  servers: Array<Server>;
  url: string;
};

export type ProfileLogin = {
  name: string;
};

export type Refusal = {
  error: string;
};

export type Server = {
  name: string;
  url: string;
};

export type Session = {
  secret: string;
};

export type SignIn = {
  password: string;
};

export type State = {
  state: "first_visit" | "signed_out" | "signed_in";
};

export type Requests = {
  "GET /api/approval": { answer: Approval };
  "POST /api/approval": { body: Answer; answer: Next };
  "DELETE /api/apps/{id}": { path: { id: string }; answer: undefined };
  "POST /api/password": { body: NewPassword; answer: Session };
  "GET /api/profiles": { answer: Array<Profile> };
  "POST /api/profiles": { body: NewProfile; answer: Profile };
  "POST /api/servers": { body: NewServer; answer: undefined };
  "POST /api/session": { body: SignIn; answer: Session };
  "DELETE /api/session": { answer: undefined };
  "GET /api/state": { answer: State };
};

// Written by write-api-types.ts. Don't change it by hand.

export type Answer = {
  approve: boolean;
  /** The app's name from now on. Only an approval needs it. If it can't have this one, the answer is a 409. */
  name?: string;
  /** What the app opened the page with, unchanged. */
  query: string;
};

/** What an app asks for. */
export type Approval = {
  /** What the profile's servers are used with. */
  logins: Array<ProfileLogin>;
  /** A name for it that's free in the profile. */
  name: string;
  /** The profile's name. */
  profile: string;
  /** Where the browser goes afterwards. */
  returns_to: string;
  /** What the app calls itself. Nobody checks it. */
  says: string;
};

export type ConnectedApp = {
  connected_at: string;
  id: string;
  last_used_at: string | null;
  /** You gave it when you approved the app. No other app of the profile has it. */
  name: string;
};

export type NewPassword = {
  /** The one-time code. */
  code: string;
  password: string;
};

export type NewProfile = {
  name: string;
};

export type NewServer = {
  name: string;
  /** The profile's ID. */
  profile: string;
  url: string;
};

export type Next = {
  /** The address where the browser goes next. */
  go: string;
};

export type Profile = {
  apps: Array<ConnectedApp>;
  id: string;
  name: string;
  servers: Array<Server>;
  /** What an app needs to use it. */
  url: string;
};

export type ProfileLogin = {
  name: string;
};

/** How a `Problem` is answered. */
export type Refusal = {
  error: string;
};

export type Server = {
  name: string;
  /** Only up to the port. The rest can hold a key. */
  url: string;
};

/** What signing in gives the page. */
export type Session = {
  /** The page keeps it and sends it with every request, as `Authorization: Bearer`. */
  secret: string;
};

export type SignIn = {
  password: string;
};

export type State = {
  state: "first_visit" | "signed_out" | "signed_in";
};

export type Requests = {
  /** What the app asks for that opened the page. The request has the page's whole query, unchanged. */
  "GET /api/approval": { answer: Approval };
  "POST /api/approval": { body: Answer; answer: Next };
  /** End an app's access. It's no problem if that's already gone. */
  "DELETE /api/apps/{id}": { path: { id: string }; answer: undefined };
  /** Set the first password. */
  "POST /api/password": { body: NewPassword; answer: Session };
  /** All profiles. It doesn't contact any server. */
  "GET /api/profiles": { answer: Array<Profile> };
  "POST /api/profiles": { body: NewProfile; answer: Profile };
  /** Add a server to a profile, if it can be used. */
  "POST /api/servers": { body: NewServer; answer: undefined };
  "POST /api/session": { body: SignIn; answer: Session };
  "DELETE /api/session": { answer: undefined };
  /** Which page to show. */
  "GET /api/state": { answer: State };
};

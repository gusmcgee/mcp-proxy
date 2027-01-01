import type { ComponentProps } from "react";
import { Field } from "../components/field";

// Browsers fill the dashboard's own saved password into a password field, unless it's for a new one.
export const KeyField = (props: ComponentProps<typeof Field>) => (
  <Field type="password" autoComplete="new-password" required {...props} />
);

export const UrlField = (props: ComponentProps<typeof Field>) => (
  <Field mono inputMode="url" autoComplete="off" autoCapitalize="none" spellCheck={false} required {...props} />
);

export const HeaderField = (props: Omit<ComponentProps<typeof Field>, "label">) => (
  <Field
    label="Header"
    hint={
      <>
        Only if the server's instructions name one. Otherwise the key is sent as{" "}
        <span className="font-mono text-xs">Authorization: Bearer</span>.
      </>
    }
    autoComplete="off"
    autoCapitalize="none"
    spellCheck={false}
    {...props}
  />
);

export const NoteField = (props: Omit<ComponentProps<typeof Field>, "label">) => (
  <Field
    label="Note to apps"
    hint={'Apps read it when they start, such as "Ask before you send". To rule something out, turn its tool off.'}
    autoComplete="off"
    {...props}
  />
);

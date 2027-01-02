import type { ComponentProps } from "react";
import type * as Api from "../api.gen";
import { Beside } from "../components/beside";
import { Choice } from "../components/choice";
import { useCopy } from "../components/copy";
import { Field } from "../components/field";
import { Problem } from "../components/problem";

export const NO_CLIENT = { from: undefined as number | undefined, client: "", secret: "", scopes: "", extra: "" };
type TypedClient = typeof NO_CLIENT;
type Props = { typed: TypedClient; onTyped: (change: Partial<TypedClient>) => void; readOnly?: boolean };

export const asOwnClient = ({ from, client, secret }: TypedClient): Api.ClientId =>
  from === undefined ? { id: client, ...(secret && { secret }) } : { from_login: from };

const PLAIN = { autoComplete: "off", autoCapitalize: "none", spellCheck: false };

export const ClientFields = ({
  typed: { client, secret },
  onTyped,
  optional = false,
  ...props
}: Props & { labelBeside?: boolean; optional?: boolean }) => (
  <>
    <Field
      {...PLAIN}
      {...props}
      label="Client ID"
      hint={optional && "Only if the server needs one of your own."}
      value={client}
      onValue={(client) => onTyped({ client })}
      required={!optional}
    />
    <Field
      {...props}
      type="password"
      autoComplete="new-password"
      label="Client secret"
      hint="Only if the server gave you one."
      value={secret}
      onValue={(secret) => onTyped({ secret })}
    />
  </>
);

export function OwnClient({
  checked: { callback, help, reusable },
  typed,
  onTyped,
  readOnly,
}: Props & { checked: Api.Checked }) {
  return (
    <>
      {reusable.length > 0 && (
        <Choice
          label="Client ID from"
          options={[
            ...reusable.map(({ login, name }) => ({ value: login, title: name })),
            { value: undefined, title: "Enter another" },
          ]}
          value={typed.from}
          onValue={(from) => onTyped({ from })}
        />
      )}
      {typed.from === undefined && (
        <>
          <Callback address={callback} help={help} />
          <ClientFields labelBeside readOnly={readOnly} typed={typed} onTyped={onTyped} />
        </>
      )}
    </>
  );
}

export const PermissionsField = (props: Omit<ComponentProps<typeof Field>, "label">) => (
  <Field
    {...PLAIN}
    label="Permissions"
    hint="Optional, with spaces between them. Without any, the server's usual ones are asked for."
    {...props}
  />
);

export function OptionalSettings({ typed, onTyped, readOnly }: Props) {
  const beside = { labelBeside: true, readOnly };
  return (
    <>
      <PermissionsField {...beside} value={typed.scopes} onValue={(scopes) => onTyped({ scopes })} />
      <Field
        {...PLAIN}
        {...beside}
        label="Parameters"
        hint={
          <>
            Optional. Only if the server's instructions name some, with &amp; between them, such as{" "}
            <span className="font-mono text-xs">access_type=offline&amp;login_hint=me</span>.
          </>
        }
        value={typed.extra}
        onValue={(extra) => onTyped({ extra })}
      />
    </>
  );
}

export function Callback({ address, help }: { address: string; help?: string | null }) {
  const { button, error } = useCopy(address, "Copy");
  return (
    <Beside label="Callback">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <p className="font-mono text-xs select-all">{address}</p>
        {button}
      </div>
      <Problem error={error} />
      <p className="text-hint text-muted-foreground">
        The server asks for this address when you make a client ID there.
        {help && (
          <>
            {" "}
            <a href={help} target="_blank" rel="noreferrer" className="text-foreground underline">
              Its instructions
            </a>
          </>
        )}
      </p>
    </Beside>
  );
}

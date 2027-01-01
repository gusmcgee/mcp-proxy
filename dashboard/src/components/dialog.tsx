import { type FormEvent, type ReactNode, useEffect, useEffectEvent, useId, useRef } from "react";
import { createPortal } from "react-dom";
import { useSend } from "../send";
import { Button } from "./button";
import { Problem } from "./problem";

type Question = {
  title: string;
  action: string;
  ready?: boolean;
  change: () => Promise<unknown>;
  children: ReactNode;
};

export function Dialog({
  open,
  wide = false,
  onClose,
  ...question
}: Question & { open: boolean; wide?: boolean; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const title = useId();
  const closedByThePerson = useEffectEvent(onClose);
  useEffect(() => {
    if (!open) return;
    const element = dialog.current!;
    const listener = () => closedByThePerson();
    element.addEventListener("close", listener);
    element.showModal();
    return () => {
      element.removeEventListener("close", listener);
      // Browsers keep the rest of the page out of reach for an open dialog, even for one that is hidden with its page.
      element.close();
    };
  }, [open]);
  // A browser stops treating an open dialog as one when its place in the page changes, as it does with the order of the logins.
  return createPortal(
    <dialog
      ref={dialog}
      aria-labelledby={title}
      className={`m-auto w-[calc(100%-24px)] scroll-pb-16 panel text-foreground backdrop:bg-backdrop ${wide ? "max-w-2xl" : "max-w-md"}`}
    >
      {open && <Form id={title} {...question} />}
    </dialog>,
    document.body,
  );
}

function Form({ id, title, action, ready = true, change, children }: Question & { id: string }) {
  const form = useRef<HTMLFormElement>(null);
  const close = () => form.current?.closest("dialog")?.close();
  const { send, isPending, error } = useSend(change, close);

  function submit(event: FormEvent) {
    event.preventDefault();
    send();
  }

  return (
    <form ref={form} onSubmit={submit} className="grid gap-2 p-4 wrap-anywhere">
      <h2 id={id} className="text-base">
        {title}
      </h2>
      {children}
      <Problem error={error} />
      <div className="sticky bottom-0 -mx-4 -mb-4 flex justify-end gap-2 bg-card p-4 pt-2">
        <Button variant="outline" onClick={close}>
          Cancel
        </Button>
        <Button type="submit" disabled={isPending || !ready}>
          {action}
        </Button>
      </div>
    </form>
  );
}

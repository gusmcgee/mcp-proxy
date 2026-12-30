import type { ComponentProps, MouseEvent } from "react";

const LOOKS = {
  default: "border-primary bg-primary text-primary-foreground not-aria-disabled:hover:opacity-85",
  outline: "border-border bg-card not-aria-disabled:hover:border-foreground",
};

/**
 * While it's disabled it can't be pressed but keeps the focus. The browser's own `disabled` would send the keyboard back
 * to the top of the page.
 */
export function Button({ variant = "default", className = "", disabled = false, onClick, ...props }: ComponentProps<"button"> & { variant?: keyof typeof LOOKS }) {
  function press(event: MouseEvent<HTMLButtonElement>) {
    // Enter in a field presses its form's button too, so this also keeps the form from being sent.
    if (disabled) event.preventDefault();
    else onClick?.(event);
  }
  return (
    <button
      type="button"
      aria-disabled={disabled}
      onClick={press}
      className={`inline-flex h-8 shrink-0 cursor-pointer items-center justify-center border px-3 font-medium whitespace-nowrap aria-disabled:cursor-default aria-disabled:border-dashed aria-disabled:border-muted-foreground aria-disabled:bg-transparent aria-disabled:text-muted-foreground ${LOOKS[variant]} ${className}`}
      {...props}
    />
  );
}

import type { ComponentProps, MouseEvent } from "react";

const LOOKS = {
  default: "border-foreground bg-foreground text-card hover:opacity-85",
  outline: "border-border bg-muted hover:border-control",
  quiet: "border-transparent text-muted-foreground hover:bg-muted hover:text-foreground",
  disabled: "cursor-default border-border text-muted-foreground",
};

const SHAPE = "inline-flex shrink-0 cursor-pointer items-center justify-center border font-medium whitespace-nowrap";
const NORMAL_SIZE = "h-7 rounded-control px-2.5 pointer-coarse:h-10";
export const LOOKS_LIKE_A_BUTTON = `${SHAPE} ${NORMAL_SIZE} ${LOOKS.outline}`;

/** The browser's own `disabled` would take the focus away and send the keyboard back to the top of the page. */
export function Button({
  variant = "default",
  small = false,
  className = "",
  disabled = false,
  onClick,
  ...props
}: ComponentProps<"button"> & {
  variant?: "default" | "outline" | "quiet";
  small?: boolean;
}) {
  function press(event: MouseEvent<HTMLButtonElement>) {
    if (disabled) event.preventDefault();
    else onClick?.(event);
  }
  const size = small ? "h-5.5 rounded-[5px] px-2 text-hint pointer-coarse:h-9" : NORMAL_SIZE;
  return (
    <button
      type="button"
      aria-disabled={disabled}
      onClick={press}
      className={`${SHAPE} ${size} ${LOOKS[disabled ? "disabled" : variant]} ${className}`}
      {...props}
    />
  );
}

import { Button as Base } from "@base-ui/react/button";

const LOOKS = {
  default: "border-primary bg-primary text-primary-foreground not-data-disabled:hover:opacity-85",
  outline: "border-border bg-card not-data-disabled:hover:border-foreground",
};

/** While it's disabled it keeps the focus, so the keyboard isn't sent back to the top of the page. */
export function Button({ variant = "default", className = "", ...props }: Base.Props & { variant?: keyof typeof LOOKS; className?: string }) {
  return (
    <Base
      focusableWhenDisabled
      className={`inline-flex h-8 shrink-0 cursor-pointer items-center justify-center border px-3 font-medium whitespace-nowrap data-disabled:cursor-default data-disabled:border-dashed data-disabled:border-muted-foreground data-disabled:bg-transparent data-disabled:text-muted-foreground ${LOOKS[variant]} ${className}`}
      {...props}
    />
  );
}

import { type KeyboardEvent, type ReactNode, useId } from "react";

const items = (menu: Element) => [...menu.querySelectorAll<HTMLElement>("[role=menuitem]")];

export function Menu({ label, children }: { label: string; children: ReactNode }) {
  const id = useId();

  function move(event: KeyboardEvent<HTMLElement>) {
    const menu = event.currentTarget;
    if (event.key === "Tab") return menu.hidePopover();
    const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    if (step === 0) return;
    event.preventDefault();
    const all = items(menu);
    all.at((all.indexOf(document.activeElement as HTMLElement) + step) % all.length)?.focus();
  }

  return (
    <>
      <button
        type="button"
        aria-label={label}
        aria-haspopup="menu"
        popoverTarget={id}
        className="grid size-5.5 shrink-0 cursor-pointer place-items-center rounded-[5px] text-muted-foreground hover:bg-muted hover:text-foreground pointer-coarse:size-10 [&:has(+:popover-open)]:bg-muted [&:has(+:popover-open)]:text-foreground"
      >
        <svg viewBox="0 0 14 14" className="size-3.5 fill-current" aria-hidden="true">
          <circle cx="2.5" cy="7" r="1.3" />
          <circle cx="7" cy="7" r="1.3" />
          <circle cx="11.5" cy="7" r="1.3" />
        </svg>
      </button>
      <div
        id={id}
        popover="auto"
        role="menu"
        tabIndex={-1}
        aria-label={label}
        onToggle={(event) => event.newState === "open" && items(event.currentTarget)[0]?.focus()}
        onKeyDown={move}
        className="inset-auto my-1.5 min-w-36 rounded-lg border border-control bg-card p-1 text-foreground shadow-lg [position-area:bottom_span-left] [position-try-fallbacks:flip-block]"
      >
        {children}
      </div>
    </>
  );
}

export function MenuItem({ onPick, children }: { onPick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      role="menuitem"
      tabIndex={-1}
      onClick={(event) => {
        // A dialog gives the focus back to what had it before it opened, which mustn't be a hidden item.
        event.currentTarget.closest<HTMLElement>("[popover]")?.hidePopover();
        onPick();
      }}
      className="flex h-6.5 w-full cursor-pointer items-center rounded-[5px] px-2 whitespace-nowrap hover:bg-muted focus-visible:-outline-offset-2 pointer-coarse:h-10"
    >
      {children}
    </button>
  );
}

import { Children, Fragment, cloneElement, isValidElement, useEffect, useRef, useState, type MouseEventHandler, type ReactNode } from "react";

function flatten(children: ReactNode): ReactNode[] {
  return Children.toArray(children).flatMap(child =>
    isValidElement<{ children?: ReactNode }>(child) && child.type === Fragment
      ? flatten(child.props.children) : [child]);
}

/** Keep the same actions and handlers on desktop and in the mobile overflow. */
export function ResponsiveToolbar({ children }: { children: ReactNode }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const close = (event: PointerEvent) => {
      if (!ref.current?.contains(event.target as Node)) setOpen(false);
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setOpen(false);
        ref.current?.querySelector<HTMLButtonElement>(".toolbar-more")?.focus();
      }
    };
    document.addEventListener("pointerdown", close);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("pointerdown", close);
      document.removeEventListener("keydown", escape);
    };
  }, [open]);
  return <div className={`toolbar responsive-toolbar${open ? " toolbar-expanded" : ""}`} ref={ref}>
    {flatten(children).map((child, index) => {
      const element = isValidElement<{ className?: string; onClick?: MouseEventHandler<HTMLButtonElement> }>(child) ? child : null;
      const className = element?.props.className ?? "";
      const placement = /error|saving-indicator/.test(className) ? "toolbar-feedback"
        : element?.type === "strong" || /toolbar-(primary|search|board-title)/.test(className)
          ? "toolbar-visible" : "toolbar-overflow";
      const action = element?.type === "button" ? cloneElement(element, {
        onClick: event => {
          element.props.onClick?.(event);
          setOpen(false);
        },
      }) : child;
      return <div key={index} className={placement}>{action}</div>;
    })}
    <button type="button" className="toolbar-more" aria-label="More actions" aria-expanded={open}
      onClick={() => setOpen(value => !value)}>⋯</button>
  </div>;
}

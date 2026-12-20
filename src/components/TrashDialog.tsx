import { useLayoutEffect, useRef, type ReactNode } from "react";

interface TrashDialogProps {
  titleId: string;
  busy: boolean;
  onCancel: () => void;
  children: ReactNode;
}

export function TrashDialog({ titleId, busy, onCancel, children }: TrashDialogProps) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const previous = document.activeElement;
    const dialog = ref.current!;
    const cancel = dialog.querySelector<HTMLElement>(".modal-actions .btn-secondary");
    (cancel ?? dialog).focus({ preventScroll: true });
    return () => {
      if (previous instanceof HTMLElement && previous.isConnected) previous.focus();
    };
  }, []);

  useLayoutEffect(() => {
    const dialog = ref.current!;
    function handleKey(event: KeyboardEvent) {
      if (event.isComposing) return;
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        if (!busy) onCancel();
      }
      if (event.key !== "Tab") return;
      const controls = Array.from(
        dialog.querySelectorAll<HTMLElement>("button:enabled, input:enabled"),
      );
      const index = controls.indexOf(document.activeElement as HTMLElement);
      if (index < 0 || (event.shiftKey ? index === 0 : index === controls.length - 1)) {
        event.preventDefault();
        const next = event.shiftKey ? controls.at(-1) : controls[0];
        (next ?? dialog).focus();
      }
    }
    window.addEventListener("keydown", handleKey, true);
    return () => window.removeEventListener("keydown", handleKey, true);
  }, [busy, onCancel]);

  return (
    <div
      ref={ref}
      tabIndex={-1}
      className="modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-labelledby={titleId}
    >
      {children}
    </div>
  );
}

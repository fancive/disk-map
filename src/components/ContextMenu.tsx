import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useI18n } from "../i18n";
import type { PathPurpose, TreeItemKind } from "../types";

export interface ContextMenuTarget {
  key: string;
  nodeId: number | null;
  name: string;
  displayName: string;
  path: string;
  kind: TreeItemKind;
  allocatedBytes: number;
  aggregated?: boolean;
  purpose: PathPurpose;
}

interface ContextMenuProps {
  target: ContextMenuTarget;
  x: number;
  y: number;
  isRoot: boolean;
  isQueued: boolean;
  onClose: () => void;
  onDrillDown: (nodeId: number) => void;
  onExpandDirectory: (nodeId: number) => void;
  onQuickLook: (path: string) => void;
  onReveal: (path: string) => void;
  onOpenInTerminal: (path: string) => void;
  onCopyPath: (path: string) => void;
  onRefreshDir: (path: string) => void;
  onToggleQueue: (target: ContextMenuTarget) => void;
  onRequestTrash: (target: ContextMenuTarget) => void;
  onViewAllInDetails?: () => void;
}

export function ContextMenu({
  target,
  x,
  y,
  isRoot,
  isQueued,
  onClose,
  onDrillDown,
  onExpandDirectory,
  onQuickLook,
  onReveal,
  onOpenInTerminal,
  onCopyPath,
  onRefreshDir,
  onToggleQueue,
  onRequestTrash,
  onViewAllInDetails,
}: ContextMenuProps) {
  const { messages } = useI18n();
  const menuRef = useRef<HTMLDivElement>(null);
  const [coords, setCoords] = useState({ left: x, top: y });

  useLayoutEffect(() => {
    const el = menuRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const pad = 8;
    const maxLeft = Math.max(pad, window.innerWidth - rect.width - pad);
    const maxTop = Math.max(pad, window.innerHeight - rect.height - pad);
    setCoords({
      left: Math.min(Math.max(pad, x), maxLeft),
      top: Math.min(Math.max(pad, y), maxTop),
    });
  }, [x, y]);

  useEffect(() => {
    const handleMouseDown = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        onClose();
      }
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      }
    };
    const handleDismiss = () => onClose();

    document.addEventListener("mousedown", handleMouseDown, true);
    window.addEventListener("keydown", handleKeyDown, true);
    window.addEventListener("blur", handleDismiss);
    window.addEventListener("resize", handleDismiss);
    return () => {
      document.removeEventListener("mousedown", handleMouseDown, true);
      window.removeEventListener("keydown", handleKeyDown, true);
      window.removeEventListener("blur", handleDismiss);
      window.removeEventListener("resize", handleDismiss);
    };
  }, [onClose]);

  const isDirectory = target.kind === "directory" && target.nodeId !== null;
  const isSummary = target.kind === "summary";
  const canStageOrTrash = !isSummary && !isRoot;

  function runAndClose(fn: () => void) {
    onClose();
    fn();
  }

  return (
    <div
      ref={menuRef}
      className="context-menu"
      role="menu"
      aria-label={messages.contextMenu.ariaLabel}
      style={{ left: `${coords.left}px`, top: `${coords.top}px` }}
      onContextMenu={(e) => e.preventDefault()}
    >
      <div className="context-menu-header" title={target.path}>
        {target.displayName}
      </div>

      {isSummary && onViewAllInDetails && (
        <button
          type="button"
          role="menuitem"
          className="context-menu-item"
          onClick={() => runAndClose(onViewAllInDetails)}
        >
          <span>{messages.sidebar.viewAllInDetails}</span>
        </button>
      )}

      {isDirectory && !isRoot && (
        <button
          type="button"
          role="menuitem"
          className="context-menu-item"
          onClick={() => runAndClose(() => onDrillDown(target.nodeId!))}
        >
          <span>{messages.contextMenu.openFolder}</span>
          <span className="context-menu-shortcut">↵</span>
        </button>
      )}

      {isDirectory && target.aggregated && (
        <button
          type="button"
          role="menuitem"
          className="context-menu-item"
          onClick={() => runAndClose(() => onExpandDirectory(target.nodeId!))}
        >
          <span>{messages.contextMenu.expandContents}</span>
        </button>
      )}

      {!isSummary && (
        <>
          {isDirectory && (!isRoot || target.aggregated) && <div className="menu-divider" />}

          <button
            type="button"
            role="menuitem"
            className="context-menu-item"
            onClick={() => runAndClose(() => onQuickLook(target.path))}
          >
            <span>{messages.contextMenu.quickLook}</span>
            <span className="context-menu-shortcut">Space</span>
          </button>

          <button
            type="button"
            role="menuitem"
            className="context-menu-item"
            onClick={() => runAndClose(() => onReveal(target.path))}
          >
            <span>{messages.contextMenu.revealInFinder}</span>
          </button>

          <button
            type="button"
            role="menuitem"
            className="context-menu-item"
            onClick={() => runAndClose(() => onOpenInTerminal(target.path))}
          >
            <span>{messages.contextMenu.openInTerminal}</span>
          </button>

          <button
            type="button"
            role="menuitem"
            className="context-menu-item"
            onClick={() => runAndClose(() => onCopyPath(target.path))}
          >
            <span>{messages.contextMenu.copyPath}</span>
            <span className="context-menu-shortcut">⌘⇧C</span>
          </button>
        </>
      )}

      {isDirectory && (
        <>
          <div className="menu-divider" />
          <button
            type="button"
            role="menuitem"
            className="context-menu-item"
            onClick={() => runAndClose(() => onRefreshDir(target.path))}
          >
            <span>{messages.contextMenu.rescanFolder}</span>
          </button>
        </>
      )}

      {canStageOrTrash && (
        <>
          <div className="menu-divider" />
          <button
            type="button"
            role="menuitem"
            className="context-menu-item"
            onClick={() => runAndClose(() => onToggleQueue(target))}
          >
            <span>
              {isQueued ? messages.contextMenu.removeFromQueue : messages.contextMenu.addToQueue}
            </span>
          </button>

          <button
            type="button"
            role="menuitem"
            className="context-menu-item danger"
            onClick={() => runAndClose(() => onRequestTrash(target))}
          >
            <span>{messages.contextMenu.moveToTrash}</span>
            <span className="context-menu-shortcut">⌘⌫</span>
          </button>
        </>
      )}
    </div>
  );
}

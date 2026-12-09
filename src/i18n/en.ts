export const en = {
  scanMode: {
    full: "Full scan",
    incremental: "Incremental",
    subtree_refresh: "Subtree refresh",
  },
  summary: {
    suffix: "Summary",
    git: ".git · Summary",
    otherItems: "Other items",
    looseFiles: "Loose files",
  },
  header: {
    loadingRootPath: "Loading...",
    refreshButton: "Refresh",
    scanningButton: "Scanning",
    stopButton: "Stop",
    stoppingButton: "Stopping...",
    refreshTooltip: "Fast incremental refresh using system change logs",
    stopTooltip: "Stop the active scan and keep partial results",
    moreActions: "More actions",
    scanning: "Scanning...",
    stopping: "Stopping...",
    stoppedPartial: "Stopped · partial results",
    scanningDirs: (count: string) => `Scanning · ${count} folders`,
    refreshed: (mode: string, duration: string) => `Refreshed · ${mode} ${duration}`,
    refreshedIncremental: (mode: string, duration: string, dirtyCount: string, dirtyRaw: number) =>
      `Refreshed · ${mode} ${duration} (${dirtyCount} ${dirtyRaw === 1 ? "change" : "changes"})`,
    menu: {
      fullRescan: "Full rescan",
      pickFolder: "Choose folder...",
      pickFolderTitle: "Choose folder to scan",
      scanHome: "Scan Home (~)",
      scanDataVolume: "Scan Data volume (/System/Volumes/Data)",
      exportHtml: "Export HTML snapshot...",
      openFda: "Full Disk Access settings",
      summarizeSmall: "Group small-file folders",
      includeCloud: "Include Desktop & Cloud",
      theme: "Theme",
      themeGroup: "Switch theme",
      themeAuto: "Auto",
      themeLight: "Light",
      themeDark: "Dark",
      language: "Language",
      languageGroup: "Switch language",
    },
  },
  volume: {
    ariaLabel: "Disk usage summary",
    total: "Total",
    scanned: "Scanned",
    unlocated: "Unlocated",
    viewInaccessible: "View inaccessible paths",
    systemAndOther: "System & Other",
    systemReserved: "System Reserved",
    available: "Available",
  },
  tabs: {
    ariaLabel: "Primary views",
    map: "Space Map",
    details: "Disk Details",
    errors: "Inaccessible",
  },
  toolbar: {
    goUp: "Up one folder",
    breadcrumbsAria: "Folder path navigation",
    expandCollapsedCrumbs: "Show collapsed parent folders",
    collapsedCrumbsMenu: "Collapsed parent folders",
    currentFolder: "Current folder",
    depthLabel: "Depth",
    depthAuto: "Auto",
    depth1: "1 level",
    depth2: "2 levels",
    depth3: "3 levels",
    depth4: "4 levels",
    searchPlaceholder: "Search paths...",
    searchAria: "Search scanned paths",
    searchResultsAria: "Search results",
    searchLoading: "Searching...",
    searchEmpty: "No matching paths",
    scanProgressDirs: (count: string) => `Scanning ${count} folders`,
  },
  loading: {
    scanningTitle: "Scanning disk usage...",
    progress: (dirs: string, files: string, bytes: string) =>
      `Scanned ${dirs} folders · ${files} files · ${bytes}`,
  },
  toast: {
    close: "Dismiss notice",
    exportSuccess: (fileName: string, fullPath: string) =>
      `Saved HTML snapshot: ${fileName} (${fullPath})`,
    exportDesktopOnly: "Offline HTML snapshot export is available in the desktop app.",
  },
  treemap: {
    empty: "No items to display in this folder",
    fileCount: (count: string, raw: number) => `${count} ${raw === 1 ? "file" : "files"}`,
    foldedHint: (levels: number, path: string) =>
      `Folded ${levels} single-dominant levels · ${path}`,
  },
  sidebar: {
    ariaLabel: "Selected item details",
    openFolder: "Open folder",
    rescanFolder: "Rescan folder",
    copyPath: "Copy path",
    copiedPath: "Copied",
    pathClickToCopy: (path: string) => `${path} (click to copy)`,
    revealInFinder: "Reveal in Finder",
    foldedNote: (levels: number) => `Folded ${levels} single-dominant levels`,
    refreshed: "Refreshed",
    partialStats: "Partial (restricted items)",
    moveToTrash: "Move to Trash...",
    expandContents: "Expand contents",
    expandingContents: "Expanding...",
    details: "Details",
    kindLabel: "Kind",
    kind: {
      directory: "Folder",
      file: "File",
      summary: "Summary",
    },
    filesLabel: "Files",
    subfoldersLabel: "Subfolders",
    modifiedLabel: "Modified",
    purposeLabel: "Purpose",
    topItems: "Top items",
    deepHotspots: "Deep hotspots",
  },
  purpose: {
    rebuildable_cache: {
      label: "Rebuildable cache",
      hint: "Cache files that apps or build tools can normally regenerate automatically.",
    },
    build_output: {
      label: "Build output",
      hint: "Compiled artifacts or dependencies that can usually be recreated by rebuilding.",
    },
    app_data: {
      label: "App data",
      hint: "Application container or support data. Verify it is no longer needed before removing.",
    },
    model_weights: {
      label: "Model weights",
      hint: "Large AI model files or checkpoints. Removing frees space but requires re-downloading later.",
    },
    general: {
      label: "General",
      hint: "General user or project files. Review contents before moving to Trash.",
    },
  },
  details: {
    viewSwitchAria: "Detail view switcher",
    directItems: (count: string) => `Direct items (${count})`,
    largestFiles: (count: string) => `Largest files (${count})`,
    apfsLedger: "APFS Ledger",
    ledger: {
      unavailable: "Physical disk and APFS ledger information is unavailable for this location.",
      diskImagesNote: "Physical APFS containers on this drive. Mounted disk images are excluded.",
      containerLabel: (device: string) => `APFS Container · ${device}`,
      metadataAndOverhead: "Metadata & overhead",
      freeSpace: "Free",
      partitionRemainder: "Partition layout remainder",
      mappedInSpaceMap: "Mapped in Space Map",
      unlocatedOnDataVolume: "Unlocated on Data volume",
    },
    columns: {
      nameAndPath: "Name & Path",
      size: "Size",
      share: "Share",
      files: "Files",
      modified: "Modified",
      actions: "Actions",
    },
    actionFinder: "Finder",
    actionTrash: "Trash",
    empty: "No data in this view",
  },
  errors: {
    bannerTitle: (count: string, raw: number) =>
      `${count} inaccessible ${raw === 1 ? "path" : "paths"}`,
    bannerTitleCombined: (errCount: string, errRaw: number, excludedCount: string) =>
      `${errCount} inaccessible ${errRaw === 1 ? "path" : "paths"} · ${excludedCount} skipped by default`,
    bannerTitleExcludedOnly: (count: string, raw: number) =>
      `${count} ${raw === 1 ? "path" : "paths"} skipped by default`,
    bannerDesc:
      "macOS blocks Mail, Messages containers, and some system folders by default. Grant Full Disk Access to Disk Map and rescan to account for unlocated space.",
    bannerDescExcludedOnly:
      "Desktop, Documents, and cloud-synced folders are skipped by default to avoid triggering on-demand downloads. Enable them below to include their space.",
    openSettings: "Open System Settings",
    rescanAfterGranting: "Rescan after granting",
    includeCloudButton: "Include Desktop & Cloud",
    searchPlaceholder: "Filter inaccessible and skipped paths...",
    shownCount: (shown: string, total: string) => `Showing ${shown} of ${total}`,
    columns: {
      path: "Path",
      status: "Status",
      reason: "Reason",
      detail: "System Detail",
    },
    status: {
      inaccessible: "Inaccessible",
      excluded: "Skipped (default)",
    },
    excludedReasons: {
      cloud_sync: "Desktop & Cloud sync",
      self_cache: "Disk Map cache",
    },
    excludedDetails: {
      cloud_sync: "Skipped by default to avoid triggering iCloud or cloud-drive downloads",
      self_cache: "Excluded to avoid counting Disk Map's own cache",
    },
    reasons: {
      permission_denied: "Permission denied",
      not_found: "Not found",
      not_a_directory: "Not a folder",
      symlink_loop: "Symlink loop",
      io_error: "I/O error",
    },
    emptyAllAccessible: "All scanned paths are accessible",
    emptyNoMatch: "No matching items",
  },
  trashModal: {
    title: "Move to Trash?",
    desc: "Move the following item to the macOS Trash. It will not be permanently erased and can be restored from the Trash at any time:",
    checking: "Checking active processes and file links...",
    purposePrefix: "Purpose",
    activeHandlesTitle:
      "Files are currently in use by running processes. Close them before moving to Trash.",
    activeHandlesMore: (count: number) =>
      `+${count} more active ${count === 1 ? "process" : "processes"}`,
    recheck: "Re-check",
    forceWithHandlesLabel:
      "I understand these processes still have files open and want to move to Trash anyway. Physical disk space is only freed after those processes close and Trash is emptied.",
    hardlinksCaveat: (count: string) =>
      `Contains ${count} hard-linked files. Moving to Trash may not immediately reclaim the full reported space.`,
    sparseCaveat: (count: string) =>
      `Contains ${count} sparse files. Moving to Trash may reclaim less physical space than the logical size.`,
    hardlinksAndSparseCaveat: (hardlinked: string, sparse: string) =>
      `Contains ${hardlinked} hard-linked and ${sparse} sparse files. Moving to Trash may not immediately reclaim the full reported space.`,
    lsofSkipped: "Process handle check was unavailable for this item.",
    partialInspection: "Inspection sampled part of this large folder due to size limits.",
    preflightFailed: "Unable to inspect this target before moving to Trash:",
    cancel: "Cancel",
    confirm: "Move to Trash",
    moving: "Moving...",
  },
} as const;

type WidenMessageTree<T> = T extends (...args: infer A) => infer R
  ? (...args: A) => R
  : T extends string
    ? string
    : { readonly [K in keyof T]: WidenMessageTree<T[K]> };

export type Messages = WidenMessageTree<typeof en>;

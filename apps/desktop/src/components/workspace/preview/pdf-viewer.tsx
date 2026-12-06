import type { ChangePageTarget } from "@/hooks/use-first-changed-page";
import {
  memo,
  useCallback,
  useRef,
  useEffect,
  useLayoutEffect,
  useState,
} from "react";
import { LoaderIcon } from "lucide-react";
import { open as shellOpen } from "@tauri-apps/plugin-shell";
import { ask } from "@/lib/backend/desktop-host";
import {
  getCachedDocument,
  type DocCacheResult,
  getOrOpenDocument,
} from "@/lib/mupdf/pdf-doc-cache";
import { LOCAL_ZOOM_SHORTCUTS_ATTR } from "@/lib/app-zoom";
import { PdfSearch, type PdfMatch } from "./pdf-search";
import { MupdfPage } from "./mupdf-page";
import { createLogger } from "@/lib/debug/logger";
import { APP_VISIBILITY_RESTORED } from "@/lib/debug/log-store";
import type { PageSize } from "@/lib/mupdf/types";

const log = createLogger("pdf-viewer");

const MIN_PDF_SCALE = 0.25;
const MAX_PDF_SCALE = 4;
const MOUSE_WHEEL_ZOOM_SENSITIVITY = 0.00125;
const TRACKPAD_PINCH_ZOOM_SENSITIVITY = 0.012;
const MAX_MOUSE_WHEEL_FACTOR_PER_EVENT = 1.22;
const MAX_TRACKPAD_PINCH_FACTOR_PER_EVENT = 1.28;

type WebKitGestureEvent = Event & {
  scale?: number;
  clientX?: number;
  clientY?: number;
};

function clampPdfScale(value: number): number {
  return Math.max(MIN_PDF_SCALE, Math.min(MAX_PDF_SCALE, value));
}

function isModifiedZoomWheel(event: WheelEvent): boolean {
  return (event.metaKey || event.ctrlKey) && !event.altKey;
}

function isWheelInsidePdfViewer(
  event: WheelEvent,
  container: HTMLElement,
): boolean {
  if (event.target instanceof Node && container.contains(event.target)) {
    return true;
  }

  if (
    event
      .composedPath()
      .some((target) => target instanceof Node && container.contains(target))
  ) {
    return true;
  }

  const rect = container.getBoundingClientRect();
  return (
    event.clientX >= rect.left &&
    event.clientX <= rect.right &&
    event.clientY >= rect.top &&
    event.clientY <= rect.bottom
  );
}

function isTrackpadPinchWheel(
  event: WheelEvent,
  isCtrlKeyDown: boolean,
  isMetaKeyDown: boolean,
): boolean {
  return (
    event.ctrlKey &&
    !event.metaKey &&
    !isCtrlKeyDown &&
    !isMetaKeyDown &&
    event.deltaMode === WheelEvent.DOM_DELTA_PIXEL &&
    Math.abs(event.deltaX) < 1 &&
    event.deltaZ === 0
  );
}

function clampZoomFactor(factor: number, maxFactor: number): number {
  if (!Number.isFinite(factor) || factor <= 0) return 1;
  return Math.max(1 / maxFactor, Math.min(maxFactor, factor));
}

function getWheelZoomFactor(
  event: WheelEvent,
  isTrackpadPinch: boolean,
): number {
  if (event.deltaY === 0) return 1;

  if (
    !isTrackpadPinch &&
    (event.deltaMode === WheelEvent.DOM_DELTA_LINE ||
      event.deltaMode === WheelEvent.DOM_DELTA_PAGE)
  ) {
    return event.deltaY < 0 ? 1.16 : 1 / 1.16;
  }

  const sensitivity = isTrackpadPinch
    ? TRACKPAD_PINCH_ZOOM_SENSITIVITY
    : MOUSE_WHEEL_ZOOM_SENSITIVITY;
  const maxFactor = isTrackpadPinch
    ? MAX_TRACKPAD_PINCH_FACTOR_PER_EVENT
    : MAX_MOUSE_WHEEL_FACTOR_PER_EVENT;

  return clampZoomFactor(Math.exp(-event.deltaY * sensitivity), maxFactor);
}

interface PageZoomAnchor {
  pageNumber: number;
  pdfX: number;
  pdfY: number;
}

interface PendingZoomScroll {
  anchorClientX: number;
  anchorClientY: number;
  pageAnchor: PageZoomAnchor | null;
  fallbackAnchorX: number;
  fallbackAnchorY: number;
  fallbackRatio: number;
  nextScale: number;
  containerLeft: number;
  containerTop: number;
}

function findPageZoomAnchor(
  container: HTMLElement,
  clientX: number,
  clientY: number,
  scale: number,
): PageZoomAnchor | null {
  if (scale <= 0) return null;

  const pages = Array.from(container.querySelectorAll(".mupdf-page"));
  let bestPage: HTMLElement | null = null;
  let bestDistance = Number.POSITIVE_INFINITY;

  for (const page of pages) {
    const el = page as HTMLElement;
    const rect = el.getBoundingClientRect();
    const distance =
      clientY >= rect.top && clientY <= rect.bottom
        ? 0
        : Math.min(
            Math.abs(clientY - rect.top),
            Math.abs(clientY - rect.bottom),
          );

    if (distance < bestDistance) {
      bestDistance = distance;
      bestPage = el;
    }
  }

  if (!bestPage) return null;

  const pageNumber = parseInt(
    bestPage.getAttribute("data-page-number") || "0",
    10,
  );
  if (!pageNumber) return null;

  const rect = bestPage.getBoundingClientRect();
  return {
    pageNumber,
    pdfX: (clientX - rect.left) / scale,
    pdfY: (clientY - rect.top) / scale,
  };
}
/** Module-level scroll position cache: rootFileId → page number */
const scrollPositionCache = new Map<string, number>();

/** Clear all cached scroll positions (e.g., on project close). */
export function clearScrollPositionCache(): void {
  scrollPositionCache.clear();
}

export interface PdfTextSelection {
  text: string;
  pageNumber: number;
  position: { top: number; left: number };
  pdfX: number;
  pdfY: number;
}

export interface CaptureResult {
  dataUrl: string;
  pageNumber: number;
  pdfX: number;
  pdfY: number;
}

interface PdfViewerProps {
  data: ArrayBuffer;
  artifactId?: string;
  /** One-time destination bound to a completed analysis and displayed artifact. */
  changePageTarget?: ChangePageTarget;
  onChangePageShown?: (key: string) => void;
  sourceLocation?: { page: number; x: number; y: number } | null;
  selectedRegion?: { page: number; x: number; y: number };
  onPageClick?: (page: number, x: number, y: number) => void;
  renderOverlay?: (page: number) => React.ReactNode;
  scale: number;
  /** Root file ID for scroll position caching across file switches. */
  rootFileId?: string;
  positionKey?: string;
  ownerId?: string;
  documentScope?: string;
  /** Whether this viewer is currently the active/visible one (for keep-alive). */
  isActive?: boolean;
  onError?: (error: string) => void;
  onLoadSuccess?: (numPages: number) => void;
  onScaleChange?: (scale: number) => void;
  onSynctexClick?: (page: number, x: number, y: number) => void;
  onTextSelect?: (selection: PdfTextSelection | null) => void;
  onFirstPageSize?: (width: number, height: number) => void;
  onContainerResize?: (width: number, height: number) => void;
  onCurrentPageChange?: (page: number) => void;
  scrollToPageRef?: React.RefObject<((page: number) => void) | null>;
  captureMode?: boolean;
  onCapture?: (result: CaptureResult) => void;
  onCancelCapture?: () => void;
}

export const PdfViewer = memo(function PdfViewer({
  data,
  artifactId,
  changePageTarget,
  onChangePageShown,
  selectedRegion,
  sourceLocation,
  onPageClick,
  renderOverlay,
  scale,
  rootFileId,
  positionKey,
  ownerId = rootFileId,
  documentScope = "",
  isActive = true,
  onError,
  onLoadSuccess,
  onScaleChange,
  onSynctexClick,
  onTextSelect,
  onFirstPageSize,
  onContainerResize,
  onCurrentPageChange,
  scrollToPageRef,
  captureMode = false,
  onCapture,
  onCancelCapture,
}: PdfViewerProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);

  const [pageSizes, setPageSizes] = useState<PageSize[]>([]);
  const [viewportPages, setViewportPages] = useState({ docId: 0, pages: new Set<number>() });
  const [visiblePages, setVisiblePages] = useState({ docId: 0, pages: new Set<number>() });
  const [loading, setLoading] = useState(true);
  const docIdRef = useRef(0);
  const documentLease = useRef<DocCacheResult | undefined>(undefined);
  const takeLease = (lease: DocCacheResult) => { documentLease.current?.release(); documentLease.current = lease; };
  const loadGenRef = useRef(0);
  const [loadedDocument, setLoadedDocument] = useState<{ data: ArrayBuffer; artifactId?: string }>();
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchMatch, setSearchMatch] = useState<PdfMatch>();
  useEffect(() => {
    if (!isActive) { setSearchOpen(false); setSearchMatch(undefined); }
  }, [isActive]);
  const searchInput = useRef<HTMLInputElement>(null);
  const highlightRef = useRef<HTMLSpanElement>(null);
  const searchDocId = isActive && loadedDocument?.data === data && loadedDocument.artifactId === artifactId
    ? docIdRef.current : 0;
  const match = searchOpen && searchMatch?.docId === searchDocId ? searchMatch : undefined;
  useLayoutEffect(() => {
    if (match) highlightRef.current?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [match]);
  function closeSearch() {
    setSearchOpen(false);
    setSearchMatch(undefined);
    containerRef.current?.focus({ preventScroll: true });
  }
  function searchShortcut(e: React.KeyboardEvent) {
    if (!isActive || !(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey ||
      !["s", "f"].includes(e.key.toLowerCase())) return;
    e.preventDefault();
    e.stopPropagation();
    setSearchOpen(true);
    searchInput.current?.select();
    searchInput.current?.focus();
  }
  const appliedChange = useRef<string | undefined>(undefined);
  useEffect(() => () => { loadGenRef.current++; documentLease.current?.release(); }, []);

  const scaleRef = useRef(scale);
  scaleRef.current = scale;
  const renderedScaleRef = useRef(scale);
  const pendingZoomScrollRef = useRef<PendingZoomScroll | null>(null);
  const ctrlKeyDownRef = useRef(false);
  const metaKeyDownRef = useRef(false);
  const touchPinchRef = useRef<{
    distance: number;
    scale: number;
    x: number;
    y: number;
  } | null>(null);
  const gesturePinchRef = useRef<{ scale: number } | null>(null);
  const synctexClickRef = useRef(onSynctexClick);
  synctexClickRef.current = onSynctexClick;
  const textSelectRef = useRef(onTextSelect);
  textSelectRef.current = onTextSelect;

  // Scroll preservation across recompile
  const isFirstLoad = useRef(true);
  const savedPageRef = useRef<number>(0);
  const observedPage = useRef(0);
  useEffect(() => {
    observedPage.current = 0;
    savedPageRef.current = positionKey
      ? Number(localStorage.getItem(positionKey)) || 0
      : 0;
    function save() {
      if (positionKey && observedPage.current > 0)
        localStorage.setItem(positionKey, String(observedPage.current));
    }
    window.addEventListener("pagehide", save);
    return () => {
      save();
      window.removeEventListener("pagehide", save);
    };
  }, [positionKey]);

  // Increment on app-visibility-restored to force IntersectionObserver reconnection
  const [focusGen, setFocusGen] = useState(0);
  useEffect(() => {
    const handleRestore = () => setFocusGen((g) => g + 1);
    window.addEventListener(APP_VISIBILITY_RESTORED, handleRestore);
    return () =>
      window.removeEventListener(APP_VISIBILITY_RESTORED, handleRestore);
  }, []);

  useLayoutEffect(() => {
    renderedScaleRef.current = scale;

    const pending = pendingZoomScrollRef.current;
    if (!pending || Math.abs(pending.nextScale - scale) > 0.001) return;
    pendingZoomScrollRef.current = null;

    const container = containerRef.current;
    if (!container) return;

    if (pending.pageAnchor) {
      const pageEl = container.querySelector(
        `.mupdf-page[data-page-number="${pending.pageAnchor.pageNumber}"]`,
      ) as HTMLElement | null;
      if (pageEl) {
        const pageRect = pageEl.getBoundingClientRect();
        container.scrollLeft +=
          pageRect.left +
          pending.pageAnchor.pdfX * scale -
          pending.anchorClientX;
        container.scrollTop +=
          pageRect.top +
          pending.pageAnchor.pdfY * scale -
          pending.anchorClientY;
        return;
      }
    }

    container.scrollLeft =
      pending.fallbackAnchorX * pending.fallbackRatio -
      (pending.anchorClientX - pending.containerLeft);
    container.scrollTop =
      pending.fallbackAnchorY * pending.fallbackRatio -
      (pending.anchorClientY - pending.containerTop);
  }, [scale]);

  // Keep-alive scroll save/restore
  const savedScrollTop = useRef(0);
  const prevIsActive = useRef(isActive);
  useEffect(() => {
    if (prevIsActive.current && !isActive) {
      // Becoming hidden → save scrollTop
      if (containerRef.current) {
        savedScrollTop.current = containerRef.current.scrollTop;
      }
    } else if (!prevIsActive.current && isActive) {
      // Becoming visible → restore scrollTop
      const scrollVal = savedScrollTop.current;
      if (containerRef.current && scrollVal > 0) {
        // Use rAF to ensure layout is computed after visibility change
        requestAnimationFrame(() => {
          if (containerRef.current) {
            containerRef.current.scrollTop = scrollVal;
          }
        });
      }
    }
    prevIsActive.current = isActive;
  }, [isActive]);

  // Capture drag state
  const [dragStart, setDragStart] = useState<{ x: number; y: number } | null>(
    null,
  );
  const [dragEnd, setDragEnd] = useState<{ x: number; y: number } | null>(null);
  const [dragPageNum, setDragPageNum] = useState(0);

  const numPages = pageSizes.length;

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Control") ctrlKeyDownRef.current = true;
      if (event.key === "Meta") metaKeyDownRef.current = true;
    };
    const handleKeyUp = (event: KeyboardEvent) => {
      if (event.key === "Control") ctrlKeyDownRef.current = false;
      if (event.key === "Meta") metaKeyDownRef.current = false;
    };
    const resetModifierState = () => {
      ctrlKeyDownRef.current = false;
      metaKeyDownRef.current = false;
    };

    window.addEventListener("keydown", handleKeyDown, true);
    window.addEventListener("keyup", handleKeyUp, true);
    window.addEventListener("blur", resetModifierState);
    return () => {
      window.removeEventListener("keydown", handleKeyDown, true);
      window.removeEventListener("keyup", handleKeyUp, true);
      window.removeEventListener("blur", resetModifierState);
    };
  }, []);

  function getVisiblePage(): number {
    const container = containerRef.current;
    if (!container) return 1;
    const pages = container.querySelectorAll(".mupdf-page");
    if (pages.length === 0) return 1;
    const containerRect = container.getBoundingClientRect();
    for (const page of pages) {
      const el = page as HTMLElement;
      const rect = el.getBoundingClientRect();
      if (rect.bottom > containerRect.top + 50) {
        return parseInt(el.getAttribute("data-page-number") || "1", 10);
      }
    }
    return 1;
  }

  /** Scroll the container so the given page is at the top (with 16px offset). */
  function scrollToPage(container: HTMLElement, page: number): boolean {
    const pageEl = container.querySelector(
      `[data-page-number="${page}"]`,
    ) as HTMLElement | null;
    if (!pageEl) return false;
    const containerRect = container.getBoundingClientRect();
    const pageRect = pageEl.getBoundingClientRect();
    container.scrollTop += pageRect.top - containerRect.top - 16;
    return true;
  }

  const prevRootFileIdRef = useRef<string | undefined>(undefined);

  // Save scroll position when rootFileId is about to change
  useEffect(() => {
    return () => {
      if (prevRootFileIdRef.current && containerRef.current) {
        scrollPositionCache.set(prevRootFileIdRef.current, getVisiblePage());
      }
    };
  }, [rootFileId]); // eslint-disable-line react-hooks/exhaustive-deps

  // Load document with MuPDF (using LRU doc cache)
  useEffect(() => {
    const gen = ++loadGenRef.current;
    prevRootFileIdRef.current = rootFileId;

    const pdfData = new Uint8Array(data);

    // Validate PDF header — must start with %PDF-
    if (
      pdfData.length < 5 ||
      pdfData[0] !== 0x25 ||
      pdfData[1] !== 0x50 ||
      pdfData[2] !== 0x44 ||
      pdfData[3] !== 0x46
    ) {
      log.error("Invalid PDF data: missing %PDF- header", {
        length: pdfData.length,
        firstBytes: Array.from(pdfData.slice(0, 16)),
      });
      setLoading(false);
      onError?.("Invalid PDF data received. Try recompiling the document.");
      return;
    }

    // Fast path: synchronous cache check — avoids async gap, state churn, and re-renders
    const syncResult = getCachedDocument(pdfData, artifactId, documentScope);
    if (syncResult && syncResult.docId === docIdRef.current) {
      takeLease(syncResult);
      // Same document already displayed — only restore scroll position on file switch
      setLoadedDocument({ data, artifactId });
      isFirstLoad.current = false;
      if (rootFileId) {
        const targetPage = scrollPositionCache.get(rootFileId) ?? 0;
        if (targetPage > 0) {
          requestAnimationFrame(() => {
            const container = containerRef.current;
            if (container && gen === loadGenRef.current) scrollToPage(container, targetPage);
          });
        }
      }
      return;
    }

    // Save scroll position before reloading (for recompile of same file)
    if (containerRef.current && !isFirstLoad.current) {
      savedPageRef.current = getVisiblePage();
      if (contentRef.current) {
        contentRef.current.style.minHeight = `${contentRef.current.scrollHeight}px`;
      }
    }

    // Helper: retry-scroll to a page element with rAF retries
    const scrollToPageEl = (targetPage: number, maxAttempts = 30) => {
      const attempt = (remaining: number) => {
        const container = containerRef.current;
        if (gen !== loadGenRef.current) return;
        if (!container || remaining <= 0) {
          if (contentRef.current) contentRef.current.style.minHeight = "";
          return;
        }
        const pageEl = container.querySelector(
          `[data-page-number="${targetPage}"]`,
        ) as HTMLElement | null;
        if (pageEl && pageEl.clientHeight > 0) {
          scrollToPage(container, targetPage);
          if (contentRef.current) contentRef.current.style.minHeight = "";
        } else {
          requestAnimationFrame(() => attempt(remaining - 1));
        }
      };
      requestAnimationFrame(() => attempt(maxAttempts));
    };

    // Synchronous cache hit for a different doc (file switch to cached PDF)
    if (syncResult) {
      takeLease(syncResult);
      docIdRef.current = syncResult.docId;
      setLoadedDocument({ data, artifactId });
      setPageSizes(syncResult.pageSizes);
      setLoading(false);

      if (isFirstLoad.current && syncResult.pageSizes.length > 0) {
        onFirstPageSize?.(
          syncResult.pageSizes[0].width,
          syncResult.pageSizes[0].height,
        );
      }
      isFirstLoad.current = false;
      onLoadSuccess?.(syncResult.pageSizes.length);

      const targetPage = (rootFileId ? scrollPositionCache.get(rootFileId) : undefined) ?? savedPageRef.current;
      if (targetPage > 0) scrollToPageEl(Math.min(targetPage, syncResult.pageSizes.length));
      return;
    }

    // Cache miss — async path (first load or recompile with new content)
    setLoading(isFirstLoad.current);

    (async () => {
      try {
        const acquired = await getOrOpenDocument(
          pdfData,
          artifactId,
          documentScope,
          { ownerId, priority: isActive ? "foreground" : "background" },
        );
        if (gen !== loadGenRef.current) { acquired.release(); return; }
        takeLease(acquired);
        const { docId, pageSizes: sizes } = acquired;

        docIdRef.current = docId;
        setLoadedDocument({ data, artifactId });
        setPageSizes(sizes);
        setLoading(false);

        if (isFirstLoad.current && sizes.length > 0) {
          onFirstPageSize?.(sizes[0].width, sizes[0].height);
        }
        isFirstLoad.current = false;
        onLoadSuccess?.(sizes.length);

        const targetPage = savedPageRef.current;
        if (targetPage > 0) {
          savedPageRef.current = 0;
          scrollToPageEl(Math.min(targetPage, sizes.length));
        }
      } catch (err) {
        if (gen !== loadGenRef.current || (err instanceof DOMException && err.name === "AbortError")) return;
        setLoading(false);
        onError?.(err instanceof Error ? err.message : String(err));
      }
    })();
  }, [data, artifactId, documentScope]); // eslint-disable-line react-hooks/exhaustive-deps

  // Analysis can finish after loading and after user scrolling. Its owner explicitly
  // requests one jump; never apply it to an inactive or different PDF revision.
  useEffect(() => {
    const target = changePageTarget;
    if (!isActive || !target || target.artifactId !== artifactId || (loadedDocument?.data !== data || loadedDocument.artifactId !== artifactId) || appliedChange.current === target.key) return;
    const gen = loadGenRef.current;
    const frame = requestAnimationFrame(() => {
      const container = containerRef.current;
      if (gen !== loadGenRef.current || !container) return;
      if (scrollToPage(container, Math.min(target.page, pageSizes.length))) {
        appliedChange.current = target.key;
        onChangePageShown?.(target.key);
      }
    });
    return () => cancelAnimationFrame(frame);
  }, [changePageTarget, isActive, artifactId, loadedDocument, data, pageSizes, onChangePageShown]);

  useEffect(() => {
    if (!selectedRegion) return;
    const container = containerRef.current;
    const page = container?.querySelector(
      `[data-page-number="${selectedRegion.page}"]`,
    );
    if (container && page)
      container.scrollTop +=
        page.getBoundingClientRect().top -
        container.getBoundingClientRect().top +
        selectedRegion.y * scale -
        60;
  }, [selectedRegion?.page, selectedRegion?.x, selectedRegion?.y, pageSizes]);

  useEffect(() => {
    if (!sourceLocation) return;
    const container = containerRef.current;
    const page = container?.querySelector(
      `[data-page-number="${sourceLocation.page}"]`,
    );
    if (container && page) {
      container.scrollTop +=
        page.getBoundingClientRect().top -
        container.getBoundingClientRect().top +
        sourceLocation.y * scale -
        60;
    }
    if (container && page) {
      container.scrollLeft += page.getBoundingClientRect().left - container.getBoundingClientRect().left + sourceLocation.x * scale - container.clientWidth / 2;
      const marker = document.createElement("div");
      Object.assign(marker.style, { position: "absolute", pointerEvents: "none", left: `${sourceLocation.x * scale}px`, top: `${sourceLocation.y * scale}px`, width: "48px", height: "18px", background: "rgba(255, 190, 0, 0.35)", outline: "1px solid #d99a00", zIndex: "10" });
      page.appendChild(marker);
      const timer = window.setTimeout(() => marker.remove(), 1200);
      return () => { window.clearTimeout(timer); marker.remove(); };
    }
    // Each click creates a new location, so clicking the same heading again
    // restores its position without changing zoom or moving editor focus.
  }, [sourceLocation, pageSizes, scale]);

  // IntersectionObserver for lazy page rendering — only when active
  useEffect(() => {
    if (!isActive) return;
    const container = containerRef.current;
    if (!container) return;

    const observerDocId = docIdRef.current;
    const observer = new IntersectionObserver(
      (entries) => {
        setVisiblePages((prev) => {
          const next = new Set(prev.docId === observerDocId ? prev.pages : []);
          for (const entry of entries) {
            const el = entry.target as HTMLElement;
            const pageNum = parseInt(
              el.getAttribute("data-page-number") || "0",
              10,
            );
            if (pageNum === 0) continue;
            if (entry.isIntersecting) {
              next.add(pageNum);
            } else {
              next.delete(pageNum);
            }
          }
          return { docId: observerDocId, pages: next };
        });
      },
      {
        root: container,
        rootMargin: "200% 0px",
      },
    );

    const viewportObserver = new IntersectionObserver(entries => {
      setViewportPages(previous => {
        const next = new Set(previous.docId === observerDocId ? previous.pages : []);
        for (const entry of entries) {
          const page = Number((entry.target as HTMLElement).dataset.pageNumber);
          if (entry.isIntersecting) next.add(page); else next.delete(page);
        }
        return { docId: observerDocId, pages: next };
      });
    }, { root: container });
    const pages = container.querySelectorAll(".mupdf-page");
    pages.forEach(p => { observer.observe(p); viewportObserver.observe(p); });
    return () => { observer.disconnect(); viewportObserver.disconnect(); };
  }, [pageSizes, isActive, focusGen]);

  // Report container dimensions to parent for fit-to-width/height
  useEffect(() => {
    const container = containerRef.current;
    if (!container || !onContainerResize) return;
    let measured = false;
    let pending: number | undefined;
    const ro = new ResizeObserver(([entry]) => {
      const { width, height } = entry.contentRect;
      window.clearTimeout(pending);
      if (width <= 0 || height <= 0) return;
      // Fit immediately on open. During a resize, keep the current pages in
      // place until the divider settles instead of laying out every page per pixel.
      if (!measured) {
        measured = true;
        onContainerResize(width, height);
      } else {
        pending = window.setTimeout(() => onContainerResize(width, height), 100);
      }
    });
    ro.observe(container);
    return () => {
      ro.disconnect();
      window.clearTimeout(pending);
    };
  }, [onContainerResize]);

  // Native dblclick listener for synctex
  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    const handleDblClick = (e: MouseEvent) => {
      if (captureMode) return;
      const cb = synctexClickRef.current;
      if (!cb) return;

      const target = e.target as HTMLElement;
      const pageEl = target.closest(".mupdf-page") as HTMLElement | null;
      if (!pageEl) return;

      const pageNum = parseInt(
        pageEl.getAttribute("data-page-number") || "0",
        10,
      );
      if (pageNum === 0) return;

      const rect = pageEl.getBoundingClientRect();
      const offsetX = e.clientX - rect.left;
      const offsetY = e.clientY - rect.top;

      const currentScale = scaleRef.current;
      const pdfX = offsetX / currentScale;
      const pdfY = offsetY / currentScale;

      cb(pageNum, pdfX, pdfY);
    };

    container.addEventListener("dblclick", handleDblClick);
    return () => container.removeEventListener("dblclick", handleDblClick);
  }, [captureMode]);

  // Text selection detection via mouseup
  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    let selectionTimer: ReturnType<typeof setTimeout> | null = null;

    const cancelPendingSelection = () => {
      if (selectionTimer !== null) {
        clearTimeout(selectionTimer);
        selectionTimer = null;
      }
    };

    const handleMouseDown = () => {
      cancelPendingSelection();
    };

    const handleMouseUp = () => {
      if (captureMode) return;
      const cb = textSelectRef.current;
      if (!cb) return;

      cancelPendingSelection();

      selectionTimer = setTimeout(() => {
        selectionTimer = null;

        const sel = window.getSelection();
        const text = sel?.toString().trim();
        if (!text || text.length < 2) {
          cb(null);
          return;
        }

        const anchorEl = sel?.anchorNode?.parentElement;
        if (!anchorEl?.closest(".mupdf-text-layer")) {
          cb(null);
          return;
        }

        const pageEl = anchorEl.closest(".mupdf-page") as HTMLElement | null;
        const pageNum = pageEl
          ? parseInt(pageEl.getAttribute("data-page-number") || "1", 10)
          : 1;

        const range = sel!.getRangeAt(0);
        const rect = range.getBoundingClientRect();

        let pdfX = 0;
        let pdfY = 0;
        if (pageEl) {
          const pageRect = pageEl.getBoundingClientRect();
          const currentScale = scaleRef.current;
          pdfX = (rect.left - pageRect.left) / currentScale;
          pdfY = (rect.top - pageRect.top) / currentScale;
        }

        cb({
          text,
          pageNumber: pageNum,
          position: { top: rect.bottom, left: rect.left },
          pdfX,
          pdfY,
        });
      }, 300);
    };

    container.addEventListener("mousedown", handleMouseDown);
    container.addEventListener("mouseup", handleMouseUp);
    return () => {
      cancelPendingSelection();
      container.removeEventListener("mousedown", handleMouseDown);
      container.removeEventListener("mouseup", handleMouseUp);
    };
  }, [captureMode]);

  // Track current visible page on scroll
  const currentPageChangeRef = useRef(onCurrentPageChange);
  currentPageChangeRef.current = onCurrentPageChange;
  useEffect(() => {
    const container = containerRef.current;
    if (!container || !isActive) return;

    let rafId = 0;
    const handleScroll = () => {
      cancelAnimationFrame(rafId);
      rafId = requestAnimationFrame(() => {
        const cb = currentPageChangeRef.current;
        if (cb) {
          observedPage.current = getVisiblePage();
          cb(observedPage.current);
        }
      });
    };

    container.addEventListener("scroll", handleScroll, { passive: true });
    // Fire initial value
    handleScroll();
    return () => {
      container.removeEventListener("scroll", handleScroll);
      cancelAnimationFrame(rafId);
    };
  }, [pageSizes, isActive]);

  // Expose scrollToPage via ref
  useEffect(() => {
    if (!scrollToPageRef) return;
    scrollToPageRef.current = (page: number) => {
      const container = containerRef.current;
      if (container) scrollToPage(container, page);
    };
    return () => {
      if (scrollToPageRef) scrollToPageRef.current = null;
    };
  }, [scrollToPageRef, pageSizes]);

  // Dismiss selection toolbar on scroll
  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    const handleScroll = () => {
      const cb = textSelectRef.current;
      if (cb) cb(null);
    };

    container.addEventListener("scroll", handleScroll, { passive: true });
    return () => container.removeEventListener("scroll", handleScroll);
  }, []);

  const zoomAtPoint = useCallback(
    (nextScaleValue: number, clientX?: number, clientY?: number) => {
      if (!onScaleChange) return;

      const container = containerRef.current;
      const previousScale = scaleRef.current;
      const renderedScale = renderedScaleRef.current;
      const nextScale = clampPdfScale(nextScaleValue);
      if (Math.abs(nextScale - previousScale) < 0.001) return;

      if (!container || previousScale <= 0 || renderedScale <= 0) {
        scaleRef.current = nextScale;
        onScaleChange(nextScale);
        return;
      }

      const containerRect = container.getBoundingClientRect();
      const anchorClientX =
        clientX ?? containerRect.left + containerRect.width / 2;
      const anchorClientY =
        clientY ?? containerRect.top + containerRect.height / 2;
      const pageAnchor = findPageZoomAnchor(
        container,
        anchorClientX,
        anchorClientY,
        renderedScale,
      );
      const fallbackAnchorX =
        anchorClientX - containerRect.left + container.scrollLeft;
      const fallbackAnchorY =
        anchorClientY - containerRect.top + container.scrollTop;
      const fallbackRatio = nextScale / renderedScale;

      pendingZoomScrollRef.current = {
        anchorClientX,
        anchorClientY,
        pageAnchor,
        fallbackAnchorX,
        fallbackAnchorY,
        fallbackRatio,
        nextScale,
        containerLeft: containerRect.left,
        containerTop: containerRect.top,
      };

      scaleRef.current = nextScale;
      onScaleChange(nextScale);
    },
    [onScaleChange],
  );

  // Ctrl/Cmd + wheel zoom. Windows precision touchpad pinch arrives here too.
  useEffect(() => {
    const container = containerRef.current;
    if (!container || !onScaleChange) return;

    let frame: number | null = null;
    let pending: { scale: number; x: number; y: number } | null = null;
    const handleWheel = (e: WheelEvent) => {
      if (!isModifiedZoomWheel(e) || !isWheelInsidePdfViewer(e, container)) {
        return;
      }

      e.preventDefault();
      e.stopPropagation();

      const isTrackpadPinch = isTrackpadPinchWheel(
        e,
        ctrlKeyDownRef.current,
        metaKeyDownRef.current,
      );
      const factor = getWheelZoomFactor(e, isTrackpadPinch);
      if (Math.abs(factor - 1) < 0.0001) return;
      pending = {
        scale: clampPdfScale((pending?.scale ?? scaleRef.current) * factor),
        x: e.clientX,
        y: e.clientY,
      };
      if (frame === null)
        frame = requestAnimationFrame(() => {
          frame = null;
          const target = pending;
          pending = null;
          if (target) zoomAtPoint(target.scale, target.x, target.y);
        });
    };

    window.addEventListener("wheel", handleWheel, {
      passive: false,
    });
    return () => {
      window.removeEventListener("wheel", handleWheel);
      if (frame !== null) cancelAnimationFrame(frame);
      pending = null;
      pendingZoomScrollRef.current = null;
    };
  }, [onScaleChange, zoomAtPoint]);

  // Some WebViews report trackpad pinch through non-standard WebKit gesture
  // events instead of Ctrl/Cmd + wheel.
  useEffect(() => {
    const container = containerRef.current;
    if (!container || !onScaleChange) return;

    const readGestureScale = (event: WebKitGestureEvent) =>
      typeof event.scale === "number" && Number.isFinite(event.scale)
        ? event.scale
        : 1;

    const handleGestureStart: EventListener = (event) => {
      event.preventDefault();
      gesturePinchRef.current = { scale: scaleRef.current };
    };

    const handleGestureChange: EventListener = (event) => {
      const gesture = event as WebKitGestureEvent;
      const start = gesturePinchRef.current;
      if (!start) return;

      event.preventDefault();
      const factor =
        (start.scale * readGestureScale(gesture)) / scaleRef.current;
      zoomAtPoint(scaleRef.current * factor, gesture.clientX, gesture.clientY);
    };

    const handleGestureEnd: EventListener = () => {
      gesturePinchRef.current = null;
    };

    container.addEventListener("gesturestart", handleGestureStart, {
      passive: false,
    });
    container.addEventListener("gesturechange", handleGestureChange, {
      passive: false,
    });
    container.addEventListener("gestureend", handleGestureEnd);
    return () => {
      container.removeEventListener("gesturestart", handleGestureStart);
      container.removeEventListener("gesturechange", handleGestureChange);
      container.removeEventListener("gestureend", handleGestureEnd);
      gesturePinchRef.current = null;
    };
  }, [onScaleChange, zoomAtPoint]);

  // Two-finger touch pinch for touch-capable screens. Trackpads usually arrive
  // through the wheel path above.
  useEffect(() => {
    const container = containerRef.current;
    if (!container || !onScaleChange) return;

    const readTouchPinch = (touches: TouchList) => {
      if (touches.length < 2) return null;
      const first = touches.item(0);
      const second = touches.item(1);
      if (!first || !second) return null;
      const dx = second.clientX - first.clientX;
      const dy = second.clientY - first.clientY;
      return {
        distance: Math.hypot(dx, dy),
        x: (first.clientX + second.clientX) / 2,
        y: (first.clientY + second.clientY) / 2,
      };
    };

    const handleTouchStart = (event: TouchEvent) => {
      const pinch = readTouchPinch(event.touches);
      if (!pinch) return;
      event.preventDefault();
      touchPinchRef.current = {
        ...pinch,
        scale: scaleRef.current,
      };
    };

    const handleTouchMove = (event: TouchEvent) => {
      const start = touchPinchRef.current;
      const pinch = readTouchPinch(event.touches);
      if (!start || !pinch || start.distance <= 0) return;
      event.preventDefault();
      const factor =
        (start.scale * (pinch.distance / start.distance)) / scaleRef.current;
      zoomAtPoint(scaleRef.current * factor, pinch.x, pinch.y);
    };

    const handleTouchEnd = () => {
      if (containerRef.current && touchPinchRef.current) {
        touchPinchRef.current = null;
      }
    };

    container.addEventListener("touchstart", handleTouchStart, {
      passive: false,
    });
    container.addEventListener("touchmove", handleTouchMove, {
      passive: false,
    });
    container.addEventListener("touchend", handleTouchEnd);
    container.addEventListener("touchcancel", handleTouchEnd);
    return () => {
      container.removeEventListener("touchstart", handleTouchStart);
      container.removeEventListener("touchmove", handleTouchMove);
      container.removeEventListener("touchend", handleTouchEnd);
      container.removeEventListener("touchcancel", handleTouchEnd);
      touchPinchRef.current = null;
    };
  }, [onScaleChange, zoomAtPoint]);

  // Keyboard zoom (Cmd/Ctrl +/-), scoped to the PDF viewer.
  useEffect(() => {
    const container = containerRef.current;
    if (!container || !onScaleChange) return;

    const handleKeyDown = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      if (!mod) return;

      if (e.key === "=" || e.key === "+") {
        e.preventDefault();
        zoomAtPoint(scaleRef.current + 0.25);
      } else if (e.key === "-") {
        e.preventDefault();
        zoomAtPoint(scaleRef.current - 0.25);
      } else if (e.key === "0") {
        e.preventDefault();
        zoomAtPoint(1);
      }
    };

    container.addEventListener("keydown", handleKeyDown);
    return () => container.removeEventListener("keydown", handleKeyDown);
  }, [onScaleChange, zoomAtPoint]);

  // Intercept link clicks
  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    const handleClick = (e: MouseEvent) => {
      const target = e.target as HTMLElement;
      const anchor = target.closest("a") as HTMLAnchorElement | null;
      if (!anchor) return;
      if (!anchor.closest(".mupdf-link-layer")) return;

      e.preventDefault();
      e.stopPropagation();

      const href = anchor.getAttribute("href");
      if (!href) return;

      if (href.includes("#page=")) {
        const match = href.match(/#page=(\d+)/);
        if (match) {
          const pageNum = parseInt(match[1], 10);
          const pageEl = container.querySelector(
            `[data-page-number="${pageNum}"]`,
          ) as HTMLElement | null;
          if (pageEl) {
            pageEl.scrollIntoView({ behavior: "smooth", block: "start" });
          }
        }
        return;
      }

      if (
        href.startsWith("http://") ||
        href.startsWith("https://") ||
        href.startsWith("mailto:")
      ) {
        ask(`Open in browser?\n${href}`, {
          title: "External Link",
          kind: "info",
          okLabel: "Open",
          cancelLabel: "Cancel",
        }).then((confirmed) => {
          if (confirmed) shellOpen(href);
        });
      }
    };

    container.addEventListener("click", handleClick, true);
    return () => container.removeEventListener("click", handleClick, true);
  }, []);

  // ESC during capture: cancel drag or cancel capture mode
  useEffect(() => {
    if (!captureMode) return;
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (dragStart) {
          setDragStart(null);
          setDragEnd(null);
        } else {
          onCancelCapture?.();
        }
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [captureMode, dragStart, onCancelCapture]);

  // Capture mode: drag to select region
  const handleCaptureMouseDown = useCallback(
    (e: React.MouseEvent) => {
      if (!captureMode) return;
      const target = e.target as HTMLElement;
      const pageEl = target.closest(".mupdf-page") as HTMLElement | null;
      if (!pageEl) return;
      const pageNum = parseInt(
        pageEl.getAttribute("data-page-number") || "0",
        10,
      );
      if (!pageNum) return;
      setDragPageNum(pageNum);
      setDragStart({ x: e.clientX, y: e.clientY });
      setDragEnd(null);
    },
    [captureMode],
  );

  const handleCaptureMouseMove = useCallback(
    (e: React.MouseEvent) => {
      if (!captureMode || !dragStart) return;
      setDragEnd({ x: e.clientX, y: e.clientY });
    },
    [captureMode, dragStart],
  );

  const handleCaptureMouseUp = useCallback(
    (e: React.MouseEvent) => {
      if (!captureMode || !dragStart) {
        setDragStart(null);
        setDragEnd(null);
        return;
      }
      const end = { x: e.clientX, y: e.clientY };
      const w = Math.abs(end.x - dragStart.x);
      const h = Math.abs(end.y - dragStart.y);

      if (w < 10 || h < 10 || !onCapture) {
        setDragStart(null);
        setDragEnd(null);
        return;
      }

      const pageEl = containerRef.current?.querySelector(
        `.mupdf-page[data-page-number="${dragPageNum}"]`,
      ) as HTMLElement | null;
      const sourceCanvas = pageEl?.querySelector(
        "canvas",
      ) as HTMLCanvasElement | null;
      if (!pageEl || !sourceCanvas) {
        setDragStart(null);
        setDragEnd(null);
        return;
      }

      const pageRect = pageEl.getBoundingClientRect();
      const selLeft = Math.max(0, Math.min(dragStart.x, end.x) - pageRect.left);
      const selTop = Math.max(0, Math.min(dragStart.y, end.y) - pageRect.top);
      const selW = Math.min(pageRect.width - selLeft, w);
      const selH = Math.min(pageRect.height - selTop, h);

      const scaleX = sourceCanvas.width / pageRect.width;
      const scaleY = sourceCanvas.height / pageRect.height;
      const cropCanvas = document.createElement("canvas");
      cropCanvas.width = selW * scaleX;
      cropCanvas.height = selH * scaleY;
      const ctx = cropCanvas.getContext("2d")!;
      ctx.drawImage(
        sourceCanvas,
        selLeft * scaleX,
        selTop * scaleY,
        selW * scaleX,
        selH * scaleY,
        0,
        0,
        cropCanvas.width,
        cropCanvas.height,
      );

      const currentScale = scaleRef.current;
      const pdfX = selLeft / currentScale;
      const pdfY = selTop / currentScale;

      onCapture({
        dataUrl: cropCanvas.toDataURL("image/png"),
        pageNumber: dragPageNum,
        pdfX,
        pdfY,
      });

      setDragStart(null);
      setDragEnd(null);
    },
    [captureMode, dragStart, dragPageNum, onCapture],
  );

  const selRect =
    dragStart && dragEnd
      ? {
          left: Math.min(dragStart.x, dragEnd.x),
          top: Math.min(dragStart.y, dragEnd.y),
          width: Math.abs(dragEnd.x - dragStart.x),
          height: Math.abs(dragEnd.y - dragStart.y),
        }
      : null;

  return (
    <>
    {searchOpen && isActive && <PdfSearch docId={searchDocId} pages={numPages} ownerId={ownerId}
      inputRef={searchInput} onMatch={setSearchMatch} onClose={closeSearch} onShortcut={searchShortcut} />}
    <div
      onKeyDown={e => {
        searchShortcut(e);
        if (searchOpen && e.key === "Escape") { e.stopPropagation(); closeSearch(); }
      }}
      ref={containerRef}
      tabIndex={-1}
      {...{ [LOCAL_ZOOM_SHORTCUTS_ATTR]: "true" }}
      className="min-h-0 flex-1 overflow-auto outline-none"
      style={{
        cursor: captureMode ? "crosshair" : undefined,
        touchAction: captureMode ? "none" : "pan-x pan-y",
      }}
      onClick={(event) => {
        if (!onPageClick || window.getSelection()?.toString()) return;
        const page = (event.target as HTMLElement).closest<HTMLElement>(
          ".mupdf-page",
        );
        if (page) {
          const rect = page.getBoundingClientRect();
          onPageClick(
            Number(page.dataset.pageNumber),
            (event.clientX - rect.left) / scale,
            (event.clientY - rect.top) / scale,
          );
        }
      }}
      onMouseDownCapture={() => containerRef.current?.focus({ preventScroll: true })}
      onMouseDown={handleCaptureMouseDown}
      onMouseMove={handleCaptureMouseMove}
      onMouseUp={handleCaptureMouseUp}
    >
      <div
        ref={contentRef}
        className="flex min-w-fit flex-col items-center gap-4 p-4"
      >
        {loading && numPages === 0 && (
          <div className="flex items-center gap-2 text-muted-foreground">
            <LoaderIcon className="size-4 animate-spin" />
            Loading PDF...
          </div>
        )}
        {pageSizes.map((size, i) => (
          <MupdfPage
            key={i}
            overlay={
              match?.page === i + 1 ? <>
                {renderOverlay?.(i + 1)}
                {match.boxes.map((box, index) => (
                  <span key={index} ref={index === 0 ? highlightRef : undefined} aria-hidden="true"
                    className="pointer-events-none absolute z-10 bg-amber-400/45 outline outline-amber-600"
                    style={{ left: box.x * scale, top: box.y * scale, width: box.w * scale, height: box.h * scale }} />
                ))}
              </> : visiblePages.docId === docIdRef.current && visiblePages.pages.has(i + 1) ? renderOverlay?.(i + 1) : undefined
            }
            docId={docIdRef.current}
            pageIndex={i}
            scale={scale}
            pageWidth={size.width}
            pageHeight={size.height}
            isVisible={isActive && visiblePages.docId === docIdRef.current && visiblePages.pages.has(i + 1)}
            ownerId={ownerId}
            priority={isActive && viewportPages.docId === docIdRef.current && viewportPages.pages.has(i + 1) ? "foreground" : "background"}
          />
        ))}
      </div>
      {selRect && (
        <div
          className="pointer-events-none fixed border-2 border-primary bg-primary/10"
          style={selRect}
        />
      )}
    </div>
    </>
  );
});

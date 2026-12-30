import React, { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { CaptureUpdateAction, Excalidraw, exportToBlob, loadFromBlob } from "@excalidraw/excalidraw";
import "@excalidraw/excalidraw/index.css";

const params = new URLSearchParams(location.search);
const theme = params.has("dark") ? "dark" : "light";
const standalone = params.has("standalone");
document.body.classList.toggle("dark", theme === "dark");
document.documentElement.style.setProperty("--boar-window-inset", `${window.boarWindowInset || 0}px`);

function smoothWheel(canvas, session) {
  let dx = 0, dy = 0, frame = 0, previous = 0, cursorTimer;
  function stopPan() {
    frame = 0;
    // Keep the cursor between wheel events in the same gesture.
    cursorTimer = setTimeout(() => canvas.classList.remove("wheel-panning"), 150);
  }
  function pan(now) {
    const api = session.api;
    if (!api) { stopPan(); return; }
    const { scrollX, scrollY, zoom } = api.getAppState();
    const fraction = 1 - Math.exp(-Math.min(now - previous, 40) / 26);
    const x = Math.abs(dx) < 0.25 ? dx : dx * fraction;
    const y = Math.abs(dy) < 0.25 ? dy : dy * fraction;
    dx -= x;
    dy -= y;
    previous = now;
    api.updateScene({
      appState: { scrollX: scrollX - x / zoom.value, scrollY: scrollY - y / zoom.value },
      captureUpdate: CaptureUpdateAction.NEVER,
    });
    if (dx || dy) frame = requestAnimationFrame(pan);
    else stopPan();
  }
  function wheel(event) {
    if (!session.api || !(event.target instanceof HTMLCanvasElement) ||
        event.ctrlKey || event.metaKey || event.buttons) return;
    event.preventDefault();
    event.stopPropagation();
    const pixels = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? canvas.clientHeight : 1;
    dx += pixels * (event.shiftKey ? event.deltaY || event.deltaX : event.deltaX);
    if (!event.shiftKey) dy += pixels * event.deltaY;
    if (!frame) {
      clearTimeout(cursorTimer);
      canvas.classList.add("wheel-panning");
      previous = performance.now();
      frame = requestAnimationFrame(pan);
    }
  }
  canvas.addEventListener("wheel", wheel, { capture: true, passive: false });
  return () => {
    cancelAnimationFrame(frame);
    clearTimeout(cursorTimer);
    canvas.classList.remove("wheel-panning");
    canvas.removeEventListener("wheel", wheel, true);
  };
}

function followPanCursor(canvas) {
  if (!window.boarNativePanCursor) return;
  let target = null;
  let overCanvas = false;
  let cursor = "default";
  function update() {
    const style = target?.style.cursor;
    if (!overCanvas && style !== "grabbing") {
      observer.disconnect();
      target = null;
    }
    const next = style === "grabbing" || (overCanvas && canvas.classList.contains("wheel-panning")) ? "grabbing"
      : overCanvas && (canvas.classList.contains("hand-tool") || style === "grab") ? "grab" : "default";
    if (next === cursor) return;
    cursor = next;
    window.ipc.postMessage("cursor:" + cursor);
  }
  const observer = new MutationObserver(update);
  function enter(event) {
    if (!event.target.matches("canvas.interactive")) return;
    overCanvas = true;
    target = event.target;
    observer.observe(target, { attributeFilter: ["style"] });
    observer.observe(canvas, { attributeFilter: ["class"] });
    update();
  }
  function leave(event) {
    if (event.target !== target) return;
    overCanvas = false;
    update();
  }
  canvas.addEventListener("pointerover", enter);
  canvas.addEventListener("pointerout", leave);
  return () => {
    canvas.removeEventListener("pointerover", enter);
    canvas.removeEventListener("pointerout", leave);
    observer.disconnect();
    if (cursor !== "default") window.ipc.postMessage("cursor:default");
  };
}

async function loadDrawing() {
  if (!params.has("edit")) return {};
  const response = await fetch("./scene.png");
  if (!response.ok) throw new Error("Could not read the drawing.");
  return loadFromBlob(await response.blob(), null, null);
}

function Drawing() {
  const [api, setApi] = useState(null);
  const [scene, setScene] = useState(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const canvas = useRef(null);
  const session = useRef({ api: null, current: null, saved: null, pending: null, timer: null, flush: false, saving: false }).current;

  function reportViewport() {
    clearTimeout(session.viewportTimer);
    session.viewportTimer = null;
    if (!session.viewport || session.viewport === session.reportedViewport) return;
    session.reportedViewport = session.viewport;
    window.ipc.postMessage("viewport:" + session.viewport);
  }

  function trackViewport({ scrollX, scrollY, width, height, zoom, isLoading }) {
    if (!standalone || isLoading || !width || !height) return;
    const x = width / (2 * zoom.value) - scrollX;
    const y = height / (2 * zoom.value) - scrollY;
    const viewport = JSON.stringify({ x, y, zoom: zoom.value });
    if (viewport === session.viewport) return;
    if (!session.viewport) session.reportedViewport = viewport;
    else if (!session.viewportTimer) session.viewportTimer = setTimeout(reportViewport, 100);
    session.viewport = viewport;
  }

  function initialScene() {
    const viewport = window.boarDrawingViewport;
    if (!viewport) return { ...scene, scrollToContent: true };
    const { x, y, zoom } = viewport;
    const width = canvas.current?.clientWidth || window.innerWidth;
    const height = canvas.current?.clientHeight || window.innerHeight;
    return {
      ...scene,
      scrollToContent: false,
      appState: {
        ...scene.appState,
        scrollX: width / (2 * zoom) - x,
        scrollY: height / (2 * zoom) - y,
        zoom: { value: zoom },
      },
    };
  }

  function scheduleSave() {
    clearTimeout(session.timer);
    if (session.pending !== null) return;
    if (session.current === session.saved) {
      if (session.flush) {
        session.flush = false;
        window.boarExitRequested = false;
        window.ipc.postMessage("flushed");
      }
    } else if (session.flush) {
      void save();
    } else {
      session.timer = setTimeout(save, 1000);
    }
  }

  function changed(elements, appState, files) {
    canvas.current?.classList.toggle("hand-tool", appState.activeTool.type === "hand");
    trackViewport(appState);
    const background = appState.viewBackgroundColor;
    const revision = JSON.stringify([
      elements.filter(element => !element.isDeleted).map(element => [element.id, element.versionNonce]),
      background,
      Object.keys(files).sort(),
    ]);
    if (session.current === null) session.saved = revision;
    if (revision === session.current) return;
    const wasDirty = session.current !== null && session.current !== session.saved;
    session.current = revision;
    if (standalone) {
      scheduleSave();
    } else if (wasDirty !== (revision !== session.saved)) {
      window.ipc.postMessage(revision === session.saved ? "clean" : "dirty");
    }
  }

  useEffect(() => {
    loadDrawing().then(setScene).catch(error => setError(error.message));
    window.boarSaveFailed = message => {
      window.ipc.postMessage("save-error");
      session.flush = false;
      session.pending = null;
      session.saving = false;
      window.boarExitRequested = false;
      setError(message);
      setBusy(false);
    };
    window.boarSaveComplete = () => {
      session.saved = session.pending;
      session.pending = null;
      session.saving = false;
      setBusy(false);
      scheduleSave();
    };
    window.boarFlushDrawing = () => {
      reportViewport();
      session.flush = true;
      scheduleSave();
    };
    window.boarSaveDrawing = save;
    if (window.boarExitRequested) window.boarFlushDrawing();
    return () => {
      clearTimeout(session.timer);
      clearTimeout(session.viewportTimer);
    };
  }, []);
  useEffect(() => {
    if (!scene || !canvas.current) return;
    const stopWheel = smoothWheel(canvas.current, session);
    const stopCursor = followPanCursor(canvas.current);
    return () => {
      stopCursor?.();
      stopWheel();
    };
  }, [scene]);

  async function save() {
    const api = session.api;
    if (session.saving) return;
    if (!api) {
      window.boarSaveFailed("The drawing is still loading.");
      return;
    }
    session.saving = true;
    session.pending = session.current;
    setError("");
    setBusy(true);
    try {
      const elements = api.getSceneElements();
      if (!elements.length) {
        if (standalone) {
          window.ipc.postMessage("empty");
          return;
        }
        throw new Error("Add something to the drawing before saving.");
      }
      const png = await exportToBlob({
        elements,
        files: api.getFiles(),
        appState: {
          ...api.getAppState(),
          exportWithDarkMode: false,
          exportBackground: true,
          exportEmbedScene: true,
        },
        getDimensions: (width, height) => {
          const scale = Math.min(3, 4096 / Math.max(width, height));
          return {
            width: Math.min(4096, Math.ceil(width * scale)),
            height: Math.min(4096, Math.ceil(height * scale)),
            scale,
          };
        },
        mimeType: "image/png",
      });
      if (png.size > 48 * 1024 * 1024) throw new Error("This drawing exceeds the 48 MB attachment limit.");
      const reader = new FileReader();
      reader.onload = () => window.ipc.postMessage(reader.result);
      reader.onerror = () => window.boarSaveFailed("Could not read the preview.");
      reader.readAsDataURL(png);
    } catch (error) {
      window.boarSaveFailed(error.message);
    }
  }

  const actions = standalone ? null : <div className="boar-drawing-actions">
      <button type="button" className="boar-action" title="Back to note" aria-label="Back to note"
        disabled={busy} onClick={() => window.ipc.postMessage("close")}>
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="m10 5-7 7 7 7M3 12h17" /></svg>
        <span>Back to note</span>
      </button>
      <button type="button" className="boar-action" title="Save drawing" aria-label="Save drawing"
        disabled={busy || !api} onClick={save}>
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 3h12l4 4v14H3V3h2Zm2 0v7h10V3M7 21v-7h10v7" /></svg>
        <span>Save drawing</span>
      </button>
  </div>;
  return <main>
    <div className="boar-window-drag" onPointerDown={event => {
      if (event.button === 0) window.ipc.postMessage("drag-window");
    }} />
    {!scene && actions}
    {error && <p role="alert">{error}</p>}
    {scene && <div className="canvas" ref={canvas}>
      <Excalidraw theme={theme} excalidrawAPI={value => { session.api = value; setApi(value); }}
        onChange={changed} initialData={initialScene}
        renderTopRightUI={() => actions}
        validateEmbeddable={false} UIOptions={{ canvasActions: { loadScene: false, saveToActiveFile: false } }} />
    </div>}
  </main>;
}

createRoot(document.getElementById("root")).render(<Drawing />);

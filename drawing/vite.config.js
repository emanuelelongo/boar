import { defineConfig } from "vite";

export default defineConfig({
  plugins: [{
    name: "boar-drawing-editor",
    transform(code, id) {
      const path = id.replaceAll("\\", "/");
      if (!path.includes("/@excalidraw/excalidraw/dist/")) return;
      // These translations label Excalidraw's built-in menu actions.
      const labels = /(\b(?:exportImage|export|liveCollaboration)\s*:\s*"(?:[^"\\]|\\.)*?)(?:\.{3}|…|\\u2026)"/gu;
      code = code.replace(labels, '$1"');
      if (path.endsWith("/prod/index.js")) {
        // Use the host's Edit > Paste action when the embedded editor provides it.
        const paste = /(name:\s*"paste",\s*label:\s*"labels\.paste",\s*trackEvent:\s*\{\s*category:\s*"element"\s*\},\s*perform:\s*async\s*\([^)]*\)\s*=>\s*\{)/;
        if (!paste.test(code)) this.error("Could not locate Excalidraw's Paste action");
        code = code.replace(paste, "$1if(window.boarPasteDrawing){window.boarPasteDrawing();return false;}");
      }
      return code;
    },
  }],
});

import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import solid from "vite-plugin-solid";
import { nativeJsx } from "./native-jsx";

export default defineConfig({
  plugins: [solid({
    hot: false,
    babel: { plugins: [nativeJsx] },
    solid: { generate: "universal", moduleName: "@shobui/renderer" },
  })],
  resolve: {
    alias: {
      "@shobui/renderer": fileURLToPath(new URL("./src/renderer.ts", import.meta.url)),
      "@shobui/ui": fileURLToPath(new URL("./src/primitives.ts", import.meta.url)),
    },
  },
  publicDir: false,
  ssr: { noExternal: true, resolve: { conditions: ["browser", "module", "production"] } },
  experimental: {
    renderBuiltUrl(filename, { hostType }) {
      return hostType === "js" ? { runtime: JSON.stringify(`asset:/${filename}`) } : { relative: true };
    },
  },
  build: {
    // Use Vite's non-browser build path to avoid DOM-based module preloading.
    ssr: true,
    ssrEmitAssets: true,
    target: "es2020",
    minify: "esbuild",
    manifest: "manifest.json",
    assetsInlineLimit: 0,
    rollupOptions: {
      input: { app: fileURLToPath(new URL("./src/main.tsx", import.meta.url)) },
      output: {
        entryFileNames: "assets/[name]-[hash].js",
        chunkFileNames: "assets/[name]-[hash].js",
        assetFileNames: "assets/[name]-[hash][extname]",
      },
    },
  },
});

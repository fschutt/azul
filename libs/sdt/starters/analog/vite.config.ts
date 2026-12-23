import analog from "@analogjs/platform";
import angular from "@analogjs/vite-plugin-angular";
import nitro from "@analogjs/vite-plugin-nitro";
import { defineConfig } from "vite";

export default defineConfig({
  resolve: { mainFields: ["module"] },
  plugins: [analog({ prerender: { routes: ["/"] } }), angular(), nitro({ static: true })],
});

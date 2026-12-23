import { defineConfig } from "astro/config";

process.env.ASTRO_TELEMETRY_DISABLED = "1";

export default defineConfig({ site: "https://@HOST@" });

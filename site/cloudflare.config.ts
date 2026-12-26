import { defineConfig } from "cf/config";

export default defineConfig({
  worker: {
    name: "feather-site",
    compatibilityDate: "2026-12-01",
    domains: ["feather.risanb.com"],
    workersDev: false,
    previewUrls: false,
    assets: { notFoundHandling: "404-page" },
  },
});

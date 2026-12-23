import { defineConfig } from "vitepress";

export default defineConfig({
  title: "@NAME@",
  cleanUrls: true,
  themeConfig: { sidebar: [{ text: "Start", link: "/" }, { text: "Install", link: "/install" }] },
});

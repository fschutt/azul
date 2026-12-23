module.exports = {
  title: "@NAME@",
  url: "https://@HOST@",
  baseUrl: "/",
  presets: [
    [
      "@docusaurus/preset-classic",
      {
        docs: { routeBasePath: "/" },
        blog: false,
        pages: false,
        theme: { customCss: "./src/style.css" },
      },
    ],
  ],
  themeConfig: { navbar: { title: "@NAME@" } },
};

export default function (config) {
  config.addPassthroughCopy("src/style.css");
  config.addGlobalData("site", { title: "@NAME@" });
  return { dir: { input: "src" } };
}

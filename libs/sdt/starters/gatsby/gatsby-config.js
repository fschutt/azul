module.exports = {
  siteMetadata: { title: "@NAME@", siteUrl: "https://@HOST@" },
  // Without an adapter Gatsby gets a list of them from GitHub with every build, and runs it.
  adapter: { name: "none", adapt() {} },
};

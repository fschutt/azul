Scripts of other authors that the pages of the docs load (copied to /ui/vendor/ by `azul-doc deploy`).
The folder is not named vendor/ because the repository ignores that name.

tex-linebreak.js          tex-linebreak 0.9.0 (dist/lib.js), MIT, Robert Knight: Knuth-Plass line breaking in the browser.
                          Package data: tex-linebreak.package.json.
hyphens_en-us.js          English hyphenation patterns (hyphenation.en-us, MIT; the TeX patterns for US English),
                          in the format tex-linebreak reads.

docs-justify.js (one folder up) loads both and sets the paragraphs of `.docs-content` with them.

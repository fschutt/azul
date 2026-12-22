# Start a site from a template

## What it is

A template is a folder to start a site from. It holds an `azproxy.json` and the sample files that its kind needs. `azproxy template init` writes the folder on the command line. In AzDrive, New folder from template writes the same folder from the same table.

## How it works

Every template has a kind: `static` (files served as they are), `app` (an app that runs in the visitor's browser) or `php` (a PHP app that the app runner of a proxy starts). The templates for frameworks describe the folder that the framework's own build writes, such as `dist` or `build`, and the rules for its files. You make the project with the tool of the framework, build it, and package the folder.

A file that is in the folder already stays as it is, and the answer names it.

## Set up

1. List the templates:

```bash
azproxy template list
```

2. Write the folder of one. The default folder is the name of the template:

```bash
azproxy template init static my-site
```

The answer lists the files it wrote and ends with a `Next:` line that says what to type next.

3. Open `my-site/azproxy.json` and write your host into `hosts`, for example `"hosts": ["www.example.org"]`.

4. Put your pages in the folder, or build your framework project so that its output lands in the folder named by `package.root`.

5. [Package the folder](/pages/proxy/docs/package) and put it on a server.

In AzDrive, right-click in a folder, choose New folder from template, and pick a template. The new folder is named after the template, for example My page. Open `azproxy.json`, write the host of your site there, and choose Package as page.

<!-- scene: pages-new-folder-from-template -->

## Reference

The templates of `azproxy template`:

- `static`: static, a folder of pages that are served as they are.
- `spa`: static, a single-page app built by Vite, React or Vue (the build folder `dist`).
- `astro`: static, an Astro site (the build folder `dist`).
- `svelte`: static, a SvelteKit site with adapter-static (the build folder `build`).
- `next`: static, a Next.js static export, `output: "export"` (the build folder `out`).
- `remix`: static, a Remix static or single-page export (the build folder `build/client`).
- `gatsby`: static, a Gatsby site (the build folder `public`).
- `angular`: static, an Angular app (the build folder `dist/APP/browser`).
- `az-app`: app, an Azul app that runs in the visitor's browser: a shell page and a wasm runtime.
- `php`: php, a PHP app started by the app runner.
- `wordpress`: php, a WordPress site, started by the app runner. For trying out it has its database in a SQLite file; a site that goes live gets a database address (`azproxy relay bind`).
- `laravel`: php, a Laravel app, started by the app runner. For trying out it has its database in a SQLite file; a site that goes live gets a database address (`azproxy relay bind`).

AzDrive offers the first nine in New folder from template: Static site, Single-page app (Vite, React, Vue), Astro site, SvelteKit site, Next.js export, Remix export, Gatsby site, Angular app and Azul app in the browser. The three `php` templates are written with `azproxy template init`.

The text of a template file may hold `@NAME@` (the title of the site), `@HOST@` (a placeholder host under example.org) and `@DIR@` (the folder the template is written to). They are filled in from the name of the folder.

## Works with

- [Package a page](/pages/proxy/docs/package): the next step.
- [Sites that run an app](/pages/proxy/docs/app-sites): the `php`, `wordpress` and `laravel` templates.
- [AzDrive](/apps): New folder from template.

## More

Back to the [Page Proxy documentation](/pages/proxy/docs).

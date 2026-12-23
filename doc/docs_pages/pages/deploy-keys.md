# Deploy keys

## What it is

A deploy key puts versions of one site on your servers without a login. A CI job uses it: the job builds the pages, and the key uploads them over HTTPS. You choose what the key may do and until when, and you can stop it at any time.

## How it works

Each site has a list of its keys. You sign the list with your control key, and every server of the site holds it. The upload goes to an address of the site itself, `/.well-known/azproxy-deploy`. The key signs what it uploads, so a server knows which key a version came from.

A key may do one of three things:

- `preview`: versions that only a browser with their link sees.
- `ask`: previews, and versions that wait until you let them live.
- `live`: all of this, and versions that are live at once.

A version of a key never asks for more than the last version that you put on the site yourself: no new host, secret, database, file or program. A version that asks for more is refused, and the message names what is new. With `ask` such a version waits, and you see what is new before you let it live.

Servers of a network share the keys and the versions. A server that was off gets both from the others. After a start it takes uploads again when another server has told it which keys are stopped, or after 10 minutes without an answer.

A key that is stopped is over for good, and a version that you took back stays away: a key goes on with the next number.

## Set up

1. Put the first version of the site on the servers yourself: `azproxy deploy FOLDER`.
2. Make a key: `azproxy deploy-key create GitHub --may preview --site docs.example.org --network main`. The key is shown once.
3. Save it in the secrets of the repository under the name `AZPAGES_KEY`.
4. Add the upload to the job, as shown below.

## In a job

The secret is the whole line that `deploy-key create` shows, under the name `AZPAGES_KEY`:

```text
azlin-deploy-1:docs.example.org:3:64 HEX DIGITS
```

The job installs azproxy, whose signature the installer checks, and uploads the folder. Give the key only to the step that uploads.

## On GitHub and Forgejo

- GitHub: Settings > Secrets and variables > Actions > New repository secret.
- Forgejo: Settings > Actions > Secrets > Add secret.

```yaml
- name: Install azproxy
  run: |
    curl -fsSL https://proxy.azlin.io/install.sh | bash
    echo "$HOME/.local/bin" >> "$GITHUB_PATH"
- name: Deploy a preview
  if: github.event_name != 'pull_request' || github.event.pull_request.head.repo.full_name == github.repository
  env:
    AZPAGES_KEY: ${{ secrets.AZPAGES_KEY }}
  run: azproxy deploy public --key-env AZPAGES_KEY --preview
```

A pull request from another repository gets no secrets, so the upload is left out there.

## On GitLab

Settings > CI/CD > Variables > Add variable: visibility `Masked and hidden`, and `Protect variable` off when every branch gets a preview. The folder is in the repository, or an artifact of an earlier stage.

```yaml
preview:
  image: buildpack-deps:curl
  script:
    - curl -fsSL https://proxy.azlin.io/install.sh | env -u AZPAGES_KEY bash
    - $HOME/.local/bin/azproxy deploy public --key-env AZPAGES_KEY --preview
```

A pipeline that you start in your project for a merge request from a fork gets the key: read its changes first.

## Use it

- The upload prints the link of a preview. Open it once in the browser that is to see the version. It works for 7 days; `--minutes N` makes it shorter. Whoever reads the log of the job has the link too.
- `azproxy deploy-key list --site HOST --network NAME` shows the keys, when each was used last, from which address and for which commit, and the versions that wait for you.
- `azproxy deploy-key approve 14 --site HOST --network NAME` lets version 14 live. When it asks for something new, the command names it and asks for `--yes`. A server makes the version live only when it finds the same wishes in it.
- `azproxy deploy-key revoke GitHub --site HOST --network NAME` stops a key on every server. The answer names the servers that said so, and each one that did not: run the command again when that one answers. Its previews close. A version that is live stays live. `azproxy rollback` then goes back to the last version that no stopped key brought.
- `azproxy deploy-key rotate GitHub --site HOST --network NAME` makes a new key with the same rights and the same end, and stops the old one. Put the new one into the secrets of the repository.
- A person who leaves: AzWorkspace lists the keys that they made and asks whether to replace them. With the command, `azproxy deploy-key list --by ID` lists them.
- A key that leaked: revoke it, look at the live version, and roll back when it is not yours. A server that was not reached is named: the key works there until the server hears from another one, or until you run the command again.

## Reference

```text
azproxy deploy-key create NAME --may (preview | ask | live) --site HOST (--proxy NAME | --network NAME | --root DIR)
                          [--days N] [--previews N] [--mb-day N] [--key-file FILE] [--json]
azproxy deploy-key list --site HOST (--proxy NAME | --network NAME | --root DIR) [--json]
azproxy deploy-key approve VERSION --site HOST (--proxy NAME | --network NAME | --root DIR) [--yes] [--asks HEX]
azproxy deploy-key list --by ID [--site HOST] [--proxy NAME | --network NAME] [--json]
azproxy deploy-key rotate NAME --site HOST (--proxy NAME | --network NAME | --root DIR) [--by ID] [--key-file FILE] [--json]
azproxy deploy-key revoke NAME --site HOST (--proxy NAME | --network NAME | --root DIR) [--json]

azproxy deploy FOLDER (--key-env NAME | --key-file FILE | --key-stdin) [--site HOST] [--preview | --ask]
                      [--minutes N] [--commit ID] [--at ADDRESS] [--json]
```

- `--key-env` takes the name of the variable, never the key.
- `--commit`: the commit for the list. Without it the job's own variable is used on GitHub, Forgejo, GitLab and azci.
- `--at`: ask this server instead of every address of the site's name.
- A site whose app gets its pages made before a version is live: the job waits for them, up to 200 seconds.
- `--json`: one line with `did`, `version`, `link`, `until`, `end`, `exit` and `servers`, which has a row for each server of the site with its `state`. An IPv4 and an IPv6 address of one server are one row. When no version was put there, `error` and `message`: `deploy-ended` for a key past its end, `deploy-other-site` for a key of another site, `deploy-unknown` for one that the servers do not take, `deploy-odd-answer` when the servers of the site do not agree, `deploy-no-room` when the disk of the server is too full.
- Exit status of a deploy with a key: 0 when every server of the site has the version, 1 when one refused it, 75 when one did not answer or its state is not known. The version is live on the servers that the line names. When it is on no server: 2 refused, 64 wrong words, 75 nobody answered.
- Exit status of `deploy-key`: 0 when every server has the new list, 1 when one refused it, 75 when one did not answer.

## Limits

- A key is for one site. A site has at most 16 keys.
- A key ends after 90 days unless you say otherwise, at most 366.
- A key has at most 4 previews open unless you say otherwise, at most 8. A new preview closes the oldest.
- A key uploads at most 1024 MiB in 24 hours unless you say otherwise, and at most 200 times. A package is at most 256 MiB.
- An upload leaves 4 GiB of the server's disk free, also when it is unpacked: the setting `free-disk-mb`. `azproxy status` says when there is less.
- For a site with an app or server functions, a version is also the program that runs on your server, with the secrets and the database that the site has.
- A preview is on the address of the site itself, and its scripts act there for whoever opens the link. A preview of a site with an app, PHP in the browser, server functions or a sign-in needs a key with `live`.
- A site that follows a link takes no deploy keys.

## Works with

- [Package a page](/pages/proxy/docs/package): what the folder holds.
- [Update and roll back](/pages/proxy/docs/update-and-rollback): shares and the way back.
- [Send a page for approval](/pages/proxy/docs/approval): when a person sends the page.
- [CI secrets](/ci/docs/secrets): where a job keeps the key.

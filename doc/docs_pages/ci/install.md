# Install

## What it is

`azci` is one file. The install script puts it in a folder of your user, as your user. It checks a signed list of builds, the size and the SHA-256 of the file before anything is written there.

## How it works

The script runs five steps and prints one line for each, starting with `[n/5]`. It detects the system and the processor, fetches the signed manifest, checks its signature, fetches the build for this machine, compares size and SHA-256, and copies the file into place. On an x86-64 machine it takes the best build the processor runs.

The release key signs the manifest with two signatures, Ed25519 and ML-DSA-87. Both must verify. The script prints the id of the key at the start and at the end, so you can compare it with the published id. After an install it keeps the serial of the manifest next to the program, and a manifest with a lower serial is refused.

## Set up

1. On Linux or macOS, run the script:

```bash
curl -fsSL https://ci.azlin.io/install.sh | bash
```

2. On Windows, run the PowerShell script:

```powershell
irm https://ci.azlin.io/install.ps1 | iex
```

3. To read the script first, download it, read it, run it:

```bash
curl -fsSLo install.sh https://ci.azlin.io/install.sh
less install.sh
bash install.sh
```

4. If the last lines say the install folder is not on your PATH, add it as they show:

```bash
export PATH="$HOME/.local/bin:$PATH"
```

5. Check the install:

```bash
azci --version
```

The script ends with the line `Next: ...` that names the next command.

## Reference

The script runs as your user. It writes the program to `~/.local/bin/azci` on Linux and macOS, and to `%LOCALAPPDATA%\Programs\azlin` on Windows. It uses no sudo and leaves the shell profile alone.

Variables, all optional:

- `AZLIN_INSTALL_DIR`: the install folder.
- `AZLIN_INSTALL_SOURCE`: an https address or a folder with a full path to take the files from.
- `AZLIN_INSTALL_MAX_AGE_DAYS`: how many days old a manifest may be, 1 to 99999 (400 by default).
- `TMPDIR`: the folder for temporary files.

Exit codes of the script:

- 0: installed.
- 1: unexpected failure.
- 2: this system or this copy cannot install.
- 3: a file could not be fetched.
- 4: a check failed (signature, SHA-256, size, manifest, age or serial). The install folder is unchanged.
- 5: a file could not be written into the install folder.

The scripts cover Linux, macOS and Windows on x86-64 and arm64. `install.sh` needs bash: `curl ... | bash`.

Add azci to other machines with `azci install --ssh USER@HOST --key FILE`, see [Machines](/ci/docs/machines). `azci update` shows the version of each machine and `azci update --apply` takes the newest release; `azci update --rollback` puts the previous file back. On one computer the release comes from the source of this script, with the same checks.

## Works with

- [Machines](/ci/docs/machines): put azci on more machines.
- [Azlin CI download page](/ci/ctl): the program as a file for each system.

## More

Back to the [WASM CI documentation](/ci/docs).

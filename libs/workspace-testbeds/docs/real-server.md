# Real server

A computer with sshd, systemd and the real Stalwart. This is not a simulator. The tests of the app and of `azlin-root` use stand-ins, so here is where the orders of the app meet the real programs.

## The way to the computer

All programs of this page use the app's own SSH code, and start with the same steps:

1. Make a key if there is none, and say which line to put into `~/.ssh/authorized_keys`.
2. Show the host key and pin it only when `--accept-host-key` is given. Compare the fingerprint first.
3. Bring `azlin-root` to the server. That is the program that carries the orders of the app out as root. The app signs each order, and the server takes the orders of the first owner that it met. The key of the owner is in the folder `--owner`, and all programs share it (`azworkspace-trial-owner` in the current folder). Keep it: without it the computer takes no more orders of the trial.
4. Lock the server down: no sign-in with a password, a firewall that closes everything but SSH and the open services, and security updates.

`azlin-root` is expected beside the program that runs, or where `--program` says. It has to be built for the processor of the server.

## The programs

`azworkspace-vmtest USER@HOST` sets a mail server up, twice:

1. It gives the app's orders for the set-up.
2. It makes one mailbox and sends one mail to it.
3. It reads the state: the hashes of every file under `/etc/stalwart` and `/etc/azlin`, the hashes of the unit files, and the number of messages in the mailbox.
4. It sets everything up a second time from a model that knows nothing, and reads the state again. Each step must say `Unchanged`, and the state must be the same.
5. It puts the program of the mail drive, `azdrive`, on the server: from the published list `libs/deliver/server-binaries.json`, again after somebody took it away, from a file on this computer, with a file that is not the one of its entry, and with a version that the program itself does not confirm. The users, the group and the folders have to be those of `libs/deliver/CONTRACT.md`, and `systemd-analyze verify` has to accept both services. `--skip-deliver` leaves this part out.

`azworkspace-vmupgrade USER@HOST` sets an old Stalwart up and upgrades it: to a version that is not on the server, to one that does not start, and to the real one, also with the service killed in between. The server has to go back by itself, and the mail has to stay.

`azworkspace-vmrelay USER@HOST` sends mail through relays that it plays itself, and compares the numbers of the reputation panel with the real log. It has to run on the computer that it tries.

`azworkspace-mailcopy` runs as root on the computer that it tries, one that has the mail server already. It copies mail to a storage that it plays, loses the mailbox, and brings the mail back.

Each check is a line that starts with `PASS` or `FAIL`. The last line says how the run ended, and the exit code is 1 when one check failed.

## Run it on your own server

```text
libs/workspace-testbeds/scripts/stalwart-on-host.sh USER@HOST
```

The script builds the program and `azlin-root` if needed and runs `azworkspace-vmtest`. The first run stops after step 1 or 2 of the way and says what to do. Run the same line again. For a server with another processor build `azlin-root` for it and name it with `--program`.

The computer must have:

- SSH, and a user that is root or may use `sudo` without a password;
- systemd and `curl`;
- ports 25, 80, 443, 465, 587 and 993 free.

The server needs no way to the internet for the set-up of the mail server: every file comes from the computer that runs the test. That one needs the way to the addresses of the app's lists.

The computer is changed for real. Its firewall closes, nobody signs in with a password any more, and Stalwart runs on it. Use a new virtual machine. To start over, make a new machine.

## In CI

The job `workspace_testbeds` runs the first three programs against the runner itself: it installs `openssh-server`, authorises a key, and signs in at `127.0.0.1`. The log has every line of the output.

## Known deviations from a real mail server

The test uses a made-up domain and no DNS. The certificate is not asked for. So the test says nothing about delivery from outside, about the reverse name or about port 25 of the provider.

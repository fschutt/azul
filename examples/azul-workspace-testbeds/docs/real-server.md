# Real server

A computer with sshd, systemd and the real Stalwart. This is not a simulator. It is the only place where the install scripts run against the real programs.

## The program

`azworkspace-vmtest USER@HOST` uses the app's own SSH code. It does this:

1. Makes a key if there is none, and says which line to put into `~/.ssh/authorized_keys`.
2. Shows the host key and pins it only when `--accept-host-key` is given. Compare the fingerprint first.
3. Runs the install: host check, download, service, configure, firewall, verify.
4. Makes one mailbox with a password from the system's random numbers, and sends one mail to it.
5. Reads the state: the hashes of every file under `/etc/stalwart` and `/etc/azlin`, the hashes of the unit files, and the number of messages in the mailbox.
6. Runs the install a second time from a model that knows nothing, and reads the state again.

The test passes when the second run says `unchanged` for every step that changes the server, the hashes are equal, and the mail count is equal. Any difference is printed. The exit code is 1.

## Run it on your own server

```text
scripts/stalwart-on-host.sh USER@HOST
```

The script builds the program if needed and runs it. The first run stops after step 1 or 2 and says what to do. Run the same line again.

The computer must have:

- SSH, and a user that is root or may use `sudo` without a password;
- systemd;
- a connection to GitHub (the download of Stalwart);
- ports 25, 80, 443, 465, 587 and 993 free.

The computer is changed for real. Stalwart is installed and started. Use a new virtual machine. To start over, use the undo of the app, or make a new machine.

## In CI

The job `workspace_testbeds` runs the program against the runner itself: it installs `openssh-server`, makes a user, authorises the key, and runs `azworkspace-vmtest ci@localhost`. The log has every line of the output.

## Known deviations from a real mail server

The test uses a made-up domain and no DNS. The certificate is not asked for. So the test says nothing about delivery from outside, about the reverse name or about port 25 of the provider.

## Tests that use it

Only this program. The unit tests of the install steps (`stalwart_ssh_tests.rs` and `stalwart_plan_tests.rs` in the core crate) use scripted stand-ins and no network.

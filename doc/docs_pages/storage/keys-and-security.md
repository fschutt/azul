# Keys and security

## What it is

Customers' files are encrypted on their own devices before upload. Servers hold only unreadable ciphertext, and customer keys stay on customer devices. This page lists what you do keep: the keys that sign the cluster map, the prices and the system images, and the secrets store for the passwords of other services.

## How it works

What a server accepts is signed:

- Cluster maps and prices are signed with your cluster map key.
- System images are signed on your computer with the release key. A paired phone approves every release image.
- Servers boot only signed images, and refuse what is not signed.

What stays with the customer:

- File keys and recovery keys, on the customer's devices.
- The content of every file, which only the customer's devices can read.

A server refuses a row in the control database that it did not expect, and logs `row refused`. This means somebody changed the control database. Never sign a row you did not write.

The secrets store is an encrypted repository for the passwords and access keys of other services, such as your DNS provider and the off-site target. Your identity that opens it lives in the keychain of your computer. A recovery key is shown once when you set the store up. AzCtl never shows a stored secret again.

## Set up

1. Set up the secrets store. On the Setup screen choose Secrets store. AzCtl asks you to store the recovery key, and the window asks about it again before closing:

   ```bash
   azctl secrets init
   ```

   `--local` makes a store without a remote repository.

2. Make the cluster map key. It signs every map and every price list:

   ```bash
   azctl map key init
   azctl map key show
   ```

3. Make the release key and pair an approver phone. See [Updates](/storage/docs/updates).

## Use it

Enter or read secrets. With `-` as the value, the secret is read from standard input and stays off the command line:

```bash
azctl secrets set trial/offsite.password -
azctl secrets list
azctl secrets status
```

`secrets status` shows the presence and age of every secret AzCtl rotates or renews, never a value.

Let more than one person open the store and the daily exports. Add the public key of a person, remove a key that must not open them any more:

```bash
azctl secrets add-recipient <public key>
azctl secrets remove-recipient <public key>
```

Rotate what AzCtl makes itself. The Keys & secrets screen shows each key with its age and a Replace button:

```bash
azctl secrets rotate token-master
azctl secrets rotate node-admin --all
azctl map key rotate
```

A new map key is vouched for by the current one, and the current map is signed again with it.

Watch what renews by itself and what you must renew:

- Each server's certificate renews by itself. The Certificates page shows the days left.
- Database access of the servers renews by itself.
- Access keys of paid periods of a year need new issuer keys before 31 December: Keys and secrets, Issue, or `azctl secrets issuer-keys`.

Review what operators did:

```bash
azctl audit
```

If a phone is lost, replace it in the approver list:

```bash
azctl approvers replace <lost device id> <new device id>
```

## Reference

- `secrets init|edit|get|set|list|push|rotate|anchor|add-recipient|remove-recipient|status|issuer-keys`.
- `map key init|show|rotate`.
- `release key`, `release prepare`, `release allow-downgrade`.
- `pair`, `pair list`, `pair forget`, `approvers list|add|remove|replace|sign-next`.
- `cert issue|renew|status|import`.
- `audit`: the operator's actions of the window, newest first.

## Limits

- Keep the recovery key of the secrets store somewhere safe. A lost key with a lost computer means the store cannot be opened.
- Lost customer keys cannot be recovered by you. A customer recovers a drive with the recovery code from the app.
- A removed recipient still reads the history and the exports made before. Rotate the secrets it knew.

## Works with

- [Updates](/storage/docs/updates): signed images and the approver phone.
- [Add servers](/storage/docs/add-servers): the map key signs each map change.
- [Selling storage](/storage/docs/selling-storage): the map key signs price ladders.

## More

Back to the [Storage Server documentation](/storage/docs).

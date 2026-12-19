# Prices and billing

## What it is

WASM CI is sold at cost: you pay what the servers cost us. Prices are net, with reverse charge for EU businesses, and are given per vCPU-minute. The page [/ci](/ci) lists the prices and has an estimator for your monthly bill. Runs on your own machines are free.

## How it works

Your network has a balance of prepaid credits. A cloud run takes a hold before it starts, within the balance and the spend limits, and the job stops at its hold. The unused part returns at the end. A charged run adds its cost to its result line.

A network has a spend limit for the whole network and one for each project (a repository). A job beyond a limit or the balance ends before it starts, with exit code 9 and one line that names the limit and the command that raises it.

Runs on own, team and external nodes are free.

## Set up

1. Look at the balance, the limits and the cost of the latest charged runs:

```bash
azci credits
```

2. Pay into the balance in the browser. The command waits for the payment:

```bash
azci credits topup 20 --method card
```

3. Set a monthly limit for one project:

```bash
azci credits limit 20 --project azul
```

## Use it

Redeem the credits of a code from a top-up in the browser:

```bash
azci credits redeem AZK2-7f3k-9q2m
```

Switch a limit off (on an owner device):

```bash
azci credits limit --off --project azul
```

Show the numbers as JSON:

```bash
azci credits --project azul --json
```

An agent reads the same numbers with the tool `azci_credits`.

## Reference

- `azci credits [--project NAME] [--json] [--url URL]`
- `azci credits topup AMOUNT [--method card|sepa|paypal|usdc] [--wait T]`: `--wait` is how long it waits for the payment (15m by default). The payment page offers the other methods.
- `azci credits limit AMOUNT [--project NAME] [--yes]`, `azci credits limit --off [--project NAME]`.
- `azci credits redeem CODE`.

An owner device raises a limit or switches it off, after a typed yes. An agent or an app grant can only lower it. `--yes` confirms a raise in a script.

## Limits

- A job beyond a limit or the balance ends before it starts, with exit code 9. Raise the limit with `azci credits limit`, or top up.
- Metered storage stops taking writes while the balance is empty or a limit is used up. Reads go on.

## Works with

- [Agents](/ci/docs/agents): `azci_credits`.
- [Drive integration](/ci/docs/drive-integration): logs and artifacts on your Drive.

## More

Back to the [WASM CI documentation](/ci/docs).

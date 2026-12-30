# CI runners

## What it is
A runner is a computer that builds and tests your programs while you do something else. The CI section lists your runners with what each may do, the names of the secrets, and the agents. The runner program is Azlin CI (`azci`); see the [Azlin CI documentation](/ci/docs).

## How it works
A runner works without any setting: it builds and tests, takes heavy runs when it has 4 processors and 8 GB of memory or more, takes runs from every machine of its network, and gives a job the secrets that `azci.json` names and you approved. You can narrow each of these. The settings are signed with the key of the network and the runner itself holds every run against them. An agent is a machine of the network that sends runs and takes none. The workspace file holds only the name of a secret; the value is in a store, on the sub-page Stores. Only admins and owners of the workspace change runners, on the computer that created the network.

## Set up
1. Open CI and press "Add runner" on the page with the runners. The steps of [Add a server](/apps/workspace/docs/add-a-server) open for a build runner. Name it `Build runner 1` and give its address.
2. Put the runner program on it: in the last step, Tasks, leave CI jobs switched on and press Install. On a server that you have already, open Servers, the server and Programs, and press Install next to azci. Four steps run: Check host key, Copy program, Set up service, Test program. The same command is shown under "In a terminal:" with a Copy button.
3. A machine on the local network can ask to join. A notification says "Runner wants to join". Open CI, go to the page with the runners, press Review, and compare the Code and the Fingerprint with the screen of the other computer. Press Accept only when both are the same. Refuse ends the request. "Forward request" passes it on when somebody else created the network.
4. Open the sub-page Stores, press "New secret" and save the secret, for example `PAGES_DEPLOY_KEY`. Its name is then on the sub-page Secrets too. For a secret that is kept elsewhere, press "Add secret" there and type the name it has. Text that looks like a secret is refused and the field is emptied.
5. For a machine that an agent works on, open the sub-page Agents and tick "Agent: only sends runs" on its row.

<!-- scene: ci-runners-add -->

## Use it
Press a runner of the network to open it: its state, and which settings it follows and since when, or "Not reachable". Runners show "Idle", how many jobs they run, or for how long they have not answered, and "Up to date" or "Update to 0.4.1 available" with an Update button. A runner added over SSH says "Not checked yet" until you press "Check now". Remove takes one out and leaves the computer as it is.

Everything a runner may do is under Advanced on its card, which says how many settings differ from the defaults:
- Accepted runs: Builds, Tests, "Heavy runs from other runners", "Native runs from other runners", and Confidential computing on a processor with AMD SEV-SNP or Intel TDX. No runner takes a sealed job yet.
- Secrets for its runs: all that `azci.json` names and you approved, or only the names you tick. A name without a tick is neither sent to the runner nor given to a job there, and the run says which one was missing.
- Who may send runs: every machine of the network, or only the ones you tick. A runner refuses the others before it fetches anything, and ends the runs of a machine that you take out.

Save signs the change and sends it to the machines. One that does not answer takes it from the next machine it talks to. "Restore defaults" sets every switch back, and Save sends it. In a terminal, `azci status` says which settings a machine follows.

Rename or Remove a secret name on the sub-page Secrets. The secret itself stays in its store. On the sub-page Stores, New secret keeps a value, Show asks for Touch ID or the password of the computer and shows it, Edit replaces it, New value makes a random one, and Delete removes it. [Secrets](/ci/docs/secrets) explains how a job gets one.

Open a repository under CI jobs to run its workflows. The first time, and when a commit on its main branch opens more than before, a card shows the new hosts, the secrets with the places they go to, and what its jobs may take of the computer itself, with the commit and who made it. Allow signs the approval for every machine of the network. In a terminal, `azci config approve` asks the same. Until then the lines of before go on. See [azci.json](/ci/docs/azci-json).

The sub-page Runs lists the runs `azci` started from this computer, here or on a runner. Open a run to see its jobs, the steps of a job and the log. "Stop run" ends a run that goes.

## Reference
Sub-pages: the list of the runners, CI jobs, Runs, Secrets, Agents, Stores, Durations.
Terminal lines shown in the app: `azci install --ssh USER@HOST --key KEYFILE --name NAME --host-key SHA256:...`, `azci node requests`, `azci node accept NAME CODE`, `azci node refuse NAME`, `azci node ask NAME CODE`, `azci list`. An agent in a terminal: `azci network role MACHINE agent`.

## Limits
Every machine of the network sees the names of the repositories you approved, and the names of their secrets.
A run gets what the settings of the machine, `azci.json` and your approval all allow.
A machine that is only reached over SSH is not in the network: it has no such settings and gets no secret of this computer.
A member who only acts sees the switches dim with the line "Only admins and owners of the workspace may change the runners."

## Works with
- [Azlin CI documentation](/ci/docs)
- [Add a server](/apps/workspace/docs/add-a-server)
- [People and groups](/apps/workspace/docs/people-and-groups)

## More
Back to the [Workspace documentation](/apps/workspace/docs).

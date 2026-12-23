# CI runners

## What it is
A runner is a computer that builds and tests your programs while you do something else. The Runners section lists your runners, the names of the secrets they may see, the agents that may send them runs, and the choice about confidential compute. The runner program is Azlin CI (`azci`); see the [Azlin CI documentation](/ci/docs).

## How it works
A runner sees only what you allow. A secret goes to a runner for one job, and only to a runner that may see it. The workspace file holds only the name of a secret; the value is in a store, on the sub-page Stores. An agent is a program that sends runs to your runners for you. A new agent waits until an admin confirms it. Only admins and owners of the workspace change runners.

## Set up
1. Open Servers and add the computer with the role Runner ([Add a server](/apps/workspace/docs/add-a-server)), or open Runners, sub-page Runners, and press "Add a runner". The form of a server opens with Runner chosen. Name it `Build runner 1` and give its address.
2. Put the runner program on it. Under Programs, press Install next to azci. Four steps run: connect and check the host key, copy the program to the server, set up the user, the folders and the service, check that it answers. The same command in a terminal is shown under "The same in a terminal:" with a Copy button.
3. A machine on the local network can ask to join. A notification says "A runner wants to join". Open Runners, press Review, and compare the Code and the Fingerprint with the screen of the other computer. Press Accept only when both are the same. Refuse ends the request. "Ask the founder" passes it on when you are not the founder of the mesh.
4. Open the runner and choose what it may do with the switches: "Builds the programs", "Runs the tests", "Take heavy runs from team computers".
5. Open the sub-page Stores, press "New secret" and save the secret, for example `PAGES_DEPLOY_KEY`. Its name is then on the sub-page Secrets too. For a secret that is kept elsewhere, press "Add a secret name" there and type the name it has. Text that looks like a secret is refused and the field is emptied.
6. Open the runner again and tick the secrets it may see.
7. Open the sub-page Agents, press "Add an agent", name it `Docs agent`, and press Confirm on its row. Then allow it on the runner.

<!-- scene: ci-runners-add -->

## Use it
Each runner shows its state, what it does, and how many secrets and agents it has: "Builds", "Tests", "2 secrets", "1 agent". Machines show "Idle", "Runs 2 jobs" or "Does not answer", and "Up to date" or "Update to 0.4.1 available" with an Update button. A machine added over SSH says "Not asked yet" until you press Check now. Remove takes one out. Remove leaves the machine as it is.

Sub-page Compute: Confidential compute lets a participating runner accept encrypted external jobs while idle. Such a job is sealed: its content is hidden from you, and your files and secrets are hidden from it. Press Turn on, tick "I understand what this means" and press Turn on again. The runner can work only while idle. The app records the choice; no runner takes a sealed job yet.

Rename or Remove a secret name on the sub-page Secrets. Removing takes the name away from every runner; the secret itself stays in its store. On the sub-page Stores, New secret keeps a value, Show asks for Touch ID or the password of the computer and shows it, Edit replaces it, New value makes a random one, and Delete removes it. [Secrets](/ci/docs/secrets) explains how a job gets one.

The sub-page Runs lists the runs `azci` started from this computer, here or on a runner. Open a run to see its jobs, the steps of a job and the log. Stop ends a run that goes.

## Reference
Sub-pages: Runners, Runs, Secrets, Agents, Compute, Stores.
Runner tags: Builds, Tests, Compute on.
Agent states: Confirmed, Awaiting confirmation.
Terminal lines shown in the app: `azci install --ssh USER@HOST --key KEYFILE --name NAME --host-key SHA256:...`, `azci requests`, `azci accept NAME`, `azci refuse NAME`, `azci node ask NAME`, `azci list`.

## Limits
A runner may see a limited number of secrets and the list holds a limited number of agents; the page names the number when you reach it.
Confidential compute jobs run without secrets.
A runner that failed its last check can be switched to confidential compute after the problem is fixed.
A member who only acts sees the switches dim with the line "Only admins and owners of the workspace may change the runners."

## Works with
- [Azlin CI documentation](/ci/docs)
- [Add a server](/apps/workspace/docs/add-a-server)
- [People and groups](/apps/workspace/docs/people-and-groups)

## More
Back to the [Workspace documentation](/apps/workspace/docs).

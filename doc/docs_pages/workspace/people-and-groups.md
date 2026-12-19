# People and groups

## What it is
The People section holds the people of your workspace, the groups they belong to, and what each role may do. A person has a role in the workspace and a role in each group. Departments, teams and projects form a tree, and rules set on a group hold for everything inside it.

## How it works
Workspace roles are Owner, Administrator, Member and Guest. A workspace needs at least one owner. A guest acts on nothing and can be in a project only.

Groups come in kinds: Department, Team and Project. A department and a team hold teams and projects. A project holds no group, may take guests and may have an end day. The group Everyone holds every person who is not a guest and cannot be changed.

Membership goes up: a person in a group inside is also in the groups above. Rights go down: an admin of a group acts on every group inside it, not above it and not beside it. A group can make a rule stricter, never looser. A looser value under a stricter one stays saved and is shown as "held back".

A control that you may not press is shown dim with the reason, for example "Your role does not allow this here."

## Set up
1. Add the people. Under Mail, sub-page Mailboxes, press "Add a person", type Name `Dora Weiss` and the address before the @, and press Add. The people then appear under People, sub-page People, each with a role, groups and the state of the mailbox.
2. Open the sub-page Groups and press "New group". Choose the Kind, type the Name, for example `Engineering`, and press "Make the group".
3. Open Engineering and press "Add group inside". Make a team `Docs team`, then a project `Release 2.0`.
4. Open `Docs team` and press "Add person". Search by name or address, pick Dora, choose the Role in the group (Member, Admin or Owner) and Until: No end day, 7 days, 30 days, 90 days or A year. Press "Add person". Naming an admin or an owner needs an owner of the group.
5. A project has an end day. Pick it with the buttons: In 30 days, In 90 days, In a year, or No end day. The member's own end day shows as "until 10 Mar".

<!-- scene: people-groups-docs-team -->

## Use it
Open a person to see Role, Groups and "What the role Member allows": Read the shared files and mail, Write shared files, Add and remove people, Change servers and domains, Name owners. Press another role. The page asks "Change the role of Ben to Administrator?" and lists what they may then do and no longer do. Press "Yes, change it" or No.

To move a group, press Move, pick the place (Top level is for workspace admins; groups that cannot take it say why) and press Move. A move that loosens a rule inside needs an admin of the workspace and says how many rules become looser.

Press "Edit rules" to set rules in a group. The rules are: Devices per person, Length of a sign-in, Who approves a new device, Sign in through the company, Recovery with a passkey, What the audit records, Devices in the browser, Sharing outside the workspace. "Not set" means the group above decides. A value looser than the group above is marked and cannot be saved.

Archive hides a group and Restore brings it back. An empty group can be deleted.

To remove a person press "Remove this person". The sheet lists every effect before anything happens: stop the sign-ins, take the person out of their groups, give groups they alone own to another owner, change the keys of those groups. The files and mail of the person stay where they are. The person can be invited again.

The sub-page Permissions is read only. It lists what each workspace role may do, what each role in a group may do, and four notes.

## Reference
Workspace roles: Owner, Administrator, Member, Guest.
Group roles: Member, Admin, Owner.
Group kinds: Department, Team, Project, Everyone.
Group states: Active, Archived.
Group actions: Make a group inside, Rename a group, Move a group, Archive or restore a group, Delete an empty group, Add a person, Remove a person, Name admins and owners, Make the rules stricter.

## Limits
Each limit appears as a sentence with its number when you reach it, for example "A group holds at most N people", "Groups go at most N levels deep", "A person is in at most N groups". Remove people or groups, or flatten the tree.
A department takes people who are in no group yet, or who are in its own part of the company. For a person of another part, ask an admin of the workspace.
The day of a project end has to be in the future.

## Works with
- [Set up mail](/apps/workspace/docs/set-up-mail)
- [CI runners](/apps/workspace/docs/ci-runners)

## More
Back to the [Workspace documentation](/apps/workspace/docs).

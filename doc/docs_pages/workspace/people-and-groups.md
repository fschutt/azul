# People and groups

## What it is
The People section holds the people of your workspace, the groups they belong to, and what each role may do. A person has a role in the workspace and a role in each group. Departments, teams and projects form a tree, and rules set on a group hold for everything inside it.

## How it works
Workspace roles are Owner, Administrator, Member and Guest. A workspace needs at least one owner. A guest acts on nothing and can be in a project only.

Groups come in kinds: Department, Team and Project. A department and a team hold teams and projects. A project holds no group, may take guests and may have an end day. The group Everyone holds every person who is not a guest and cannot be changed.

Membership goes up: a person in a group inside is also in the groups above. Rights go down: an admin of a group acts on every group inside it, not above it and not beside it. A group can make a rule stricter, never looser. A looser value under a stricter one stays saved and is marked "no effect".

A control that you may not press is shown dim with the reason, for example "Your role does not allow this here."

## Set up
1. Add the people. Open People and press "Add person". Type the Name, for example `Dora Weiss`, and press Next. The first time, the page also asks for "Your name". As long as the workspace is not shared, the page Storage asks where it is kept: people, servers, websites and rules go into an encrypted folder that every member can read. Press "Create invitation" there. The page Invitation shows the invitation: press "Copy invitation", send it to Dora, and press Finish. It works once. Dora stands in the list as a member. For mail, open her in the list, type her "Email address" and press "Add address". Her mailbox is made under Mail, sub-page Mailboxes ([Set up mail](/apps/workspace/docs/set-up-mail)).
2. Open the sub-page Groups and press "New group". Choose the Kind, type the Name, for example `Engineering`, and press "Create group".
3. Open Engineering and press "Add subgroup". Create a team `Docs team`, then a project `Release 2.0`.
4. Open `Docs team` and press "Add person". Search by name or address, pick Dora, choose the Role (Member, Admin or Owner) and Until: No end date, 7 days, 30 days, 90 days or 1 year. Press "Add person". Only an owner of the group can choose admins and owners.
5. A project has an end date. Pick it with the buttons: In 30 days, In 90 days, In a year, or No end date. The member's own end date shows as "until 10 Mar".

<!-- scene: people-groups-docs-team -->

## Use it
Open a person to see Role, Groups and "Rights of the role Member": Read shared files and mail, Write shared files, Add and remove people, Change servers and domains, Choose owners. Press another role. The page asks "Change the role of Ben to Administrator?" and lists what they may then do and no longer do. Press "Change role" or Cancel.

To move a group, press Move, pick the place (Top level is for workspace admins; groups that cannot take it say why) and press Move. A move that loosens a rule inside needs an admin of the workspace and says how many rules become looser.

Press "Edit rules" to set rules in a group. The rules are: Devices per person, Sign-in duration, Approval of new devices, Single sign-on, Recovery with passkey, Audit log, Browser devices, External sharing. "Not set" means the group above decides. A value looser than the group above is marked and cannot be saved. The sign-in duration is set at the sites the people of the group sign in to. "Not active yet" marks a rule that is saved only.

Archive hides a group and Restore brings it back. An empty group can be deleted.

A change that takes access away is asked about first: the sheet says what ends where, and "Remove access" makes the change.

To remove a person, open the person and press "Remove person". Choose who takes over the mailbox and the groups. The sheet lists what ends where: the mailbox with its app passwords, API keys, signed-in apps and forwarding, the sign-in at the sites, the pages whose later versions go live by themselves, the keys on the servers with their open connections, the machines of the runners, the devices of the drives. When an administrator leaves, it also lists keys on other mailboxes that this person may have made: choose Remove or Keep. "To do by hand" names what no program can change, for example a password at a provider. Press "Remove person" again to start it.

The card "Access still open" stays on the People page until every item is done. A server that is off is asked again until it is done there. The pages of the person stay as they are, and each later version needs an approval. A key that comes back with an old copy of a server is taken away again. "Allow again" keeps one that was given back on purpose. An item to do by hand is closed with "Mark as done". The mailbox stays with its mail under "Kept mailboxes": press "New password" and give it to the successor. A group with an owner above it goes to that owner, the others to the successor. Files already copied, and programs left on a server, stay with the person.

A key on a server names nobody. The first time you press "Check access", the card "No owner" lists such keys, machines, devices and senders of pages: press Assign and choose the person and the device. When a device is lost, open the person and press "Laptop lost": what is noted for that device ends. For the mail on it, set a new password under Mail; that ends every sign-in of the mailbox.

Press Access in a group to keep a site, a server or a drive for that group. Who leaves the group loses it. Somebody who is there without being in the group is listed under "Not in this group", with Remove.

"Access log" lists who took what away from whom, and says whether a line was changed later.

The sub-page Permissions is read only. It lists what each workspace role may do and what each role in a group may do.

## Reference
Workspace roles: Owner, Administrator, Member, Guest.
Group roles: Member, Admin, Owner.
Group kinds: Department, Team, Project, Everyone.
Group states: Active, Archived.
Group actions: Create subgroup, Rename group, Move group, Archive or restore group, Delete empty group, Add person, Remove person, Choose admins and owners, Make rules stricter.

## Limits
Each limit appears as a sentence with its number when you reach it, for example "A group holds at most N people." or "A person can be in at most N groups." Remove people or groups, or flatten the tree.
A department takes people who are in no group yet, or who are in its own part of the company. For a person of another part, ask an admin of the workspace.
The end date of a project has to be in the future.

## Works with
- [Set up mail](/apps/workspace/docs/set-up-mail)
- [CI runners](/apps/workspace/docs/ci-runners)

## More
Back to the [Workspace documentation](/apps/workspace/docs).

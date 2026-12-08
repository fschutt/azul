from azlinfs import *

try:
    client = SyncClient.connect("storage.azlin.io", "demo-0000-0000")
    space = client.open_space("notes")
    folder = space.add_sync_folder("/home/user/Notes", "notes", SyncMode.TwoWay)
    status = folder.status()
    print(f"waiting: {status.pending}, conflicts: {status.conflicts}")
    run = folder.sync()
    print(f"sent {run.sent} files")
    phone = space.add_sync_folder("/home/user/Phone", "notes", SyncMode.TwoWay)
    phone_run = phone.sync()
    print(f"received {phone_run.received} files, conflicts: {phone_run.conflicts}")
except ValueError as err:
    print("sync error:", err)

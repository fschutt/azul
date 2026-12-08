from azlinfs import *

try:
    client = SyncClient.connect("storage.azlin.io", "demo-0000-0000")
    space = client.open_space("notes")
    folder = space.add_sync_folder("/home/user/Notes", "notes", SyncMode.TwoWay)
    status = folder.status()
    print(f"waiting: {status.pending}, conflicts: {status.conflicts}")
    report = folder.sync()
    print(f"sent {report.sent} files")
    phone = space.add_sync_folder("/home/user/Phone", "notes", SyncMode.TwoWay)
    phone_report = phone.sync()
    print(f"received {phone_report.received} files, conflicts: {phone_report.conflicts}")
except ValueError as err:
    print("sync error:", err)

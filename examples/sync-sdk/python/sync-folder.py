from azul import *

try:
    client = SyncClient.connect("storage.azlin.io", "demo-0000-0000")
    space = client.open_space("notes")
    folder = space.add_sync_folder("/home/user/Notes", "notes", SyncMode.TwoWay)
    status = folder.status()
    print(f"waiting: {status.pending}, conflicts: {status.conflicts}")
    report = folder.sync_now()
    print(f"sent {report.files_up} files")
    phone = space.add_sync_folder("/home/user/Phone", "notes", SyncMode.TwoWay)
    phone_report = phone.sync_now()
    print(f"received {phone_report.files_down} files, {phone_report.bytes_down} bytes")
except SyncErrorException as err:
    print("sync error:", err)

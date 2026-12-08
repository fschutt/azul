import Azlinfs

do {
    let client = try SyncClient.connect("storage.azlin.io", login: "demo-0000-0000")
    let space = try client.openSpace("notes")
    let folder = try space.addSyncFolder("/home/user/Notes", path: "notes", mode: .twoWay)
    let status = folder.status()
    print("waiting: \(status.pending), conflicts: \(status.conflicts)")
    let run = try folder.sync()
    print("sent \(run.sent) files")
    let phone = try space.addSyncFolder("/home/user/Phone", path: "notes", mode: .twoWay)
    let phone_run = try phone.sync()
    print("received \(phone_run.received) files, conflicts: \(phone_run.conflicts)")
} catch {
    print("sync error: \(error)")
}

import Azlinfs

do {
    let client = try SyncClient.connect("storage.azlin.io", login: "demo-0000-0000")
    let space = try client.openSpace("notes")
    let folder = try space.addSyncFolder("/home/user/Notes", path: "notes", mode: .twoWay)
    let status = folder.status()
    print("waiting: \(status.pending), conflicts: \(status.conflicts)")
    let report = try folder.sync()
    print("sent \(report.sent) files")
    let phone = try space.addSyncFolder("/home/user/Phone", path: "notes", mode: .twoWay)
    let phone_report = try phone.sync()
    print("received \(phone_report.received) files, conflicts: \(phone_report.conflicts)")
} catch {
    print("sync error: \(error)")
}

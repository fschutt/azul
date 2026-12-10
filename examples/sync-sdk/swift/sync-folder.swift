import Azul

do {
    let client = try SyncClient.connect("storage.azlin.io", login: "demo-0000-0000")
    let space = try client.openSpace("notes")
    let folder = try space.addSyncFolder("/home/user/Notes", path: "notes", mode: .twoWay)
    let status = folder.status()
    print("waiting: \(status.pending), conflicts: \(status.conflicts)")
    let report = try folder.syncNow()
    print("sent \(report.filesUp) files")
    let phone = try space.addSyncFolder("/home/user/Phone", path: "notes", mode: .twoWay)
    let phoneReport = try phone.syncNow()
    print("received \(phoneReport.filesDown) files, \(phoneReport.bytesDown) bytes")
} catch {
    print("sync error: \(error)")
}

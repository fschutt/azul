import com.azlin.sync.*

fun main() {
    val client = SyncClient.connect(
        "storage.azlin.io", "demo-0000-0000")
    val space = client.openSpace("notes")
    val folder = space.addSyncFolder(
        "/home/user/Notes",
        "notes",
        SyncMode.TwoWay.value)
    val status = folder.status()
    println(
        "waiting: ${status.pending}, " +
        "conflicts: ${status.conflicts}"
    )
    val report = folder.syncNow()
    println("sent ${report.filesUp} files")
    val phone = space.addSyncFolder(
        "/home/user/Phone",
        "notes",
        SyncMode.TwoWay.value)
    val phoneReport = phone.syncNow()
    println(
        "received ${phoneReport.filesDown} files, " +
        "${phoneReport.bytesDown} bytes"
    )
}

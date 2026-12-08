import com.azlinfs.*

fun main() {
    try {
        SyncClient.connect("storage.azlin.io", "demo-0000-0000").use { client ->
            client.openSpace("notes").use { space ->
                space.addSyncFolder("/home/user/Notes", "notes", SyncMode.TwoWay).use { folder ->
                    val status = folder.status()
                    println("waiting: ${status.pending}, conflicts: ${status.conflicts}")
                    val report = folder.sync()
                    println("sent ${report.sent} files")
                    val phone = space.addSyncFolder("/home/user/Phone", "notes", SyncMode.TwoWay)
                    val phone_report = phone.sync()
                    println("received ${phone_report.received} files, conflicts: ${phone_report.conflicts}")
                }
            }
        }
    } catch (err: RuntimeException) {
        System.err.println("sync error: ${err.message}")
    }
}

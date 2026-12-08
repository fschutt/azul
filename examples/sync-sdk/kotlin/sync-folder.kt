import com.azlinfs.*

fun main() {
    try {
        SyncClient.connect("storage.azlin.io", "demo-0000-0000").use { client ->
            client.openSpace("notes").use { space ->
                space.addSyncFolder("/home/user/Notes", "notes", SyncMode.TwoWay).use { folder ->
                    val status = folder.status()
                    println("waiting: ${status.pending}, conflicts: ${status.conflicts}")
                    val run = folder.sync()
                    println("sent ${run.sent} files")
                    val phone = space.addSyncFolder("/home/user/Phone", "notes", SyncMode.TwoWay)
                    val phone_run = phone.sync()
                    println("received ${phone_run.received} files, conflicts: ${phone_run.conflicts}")
                }
            }
        }
    } catch (err: RuntimeException) {
        System.err.println("sync error: ${err.message}")
    }
}

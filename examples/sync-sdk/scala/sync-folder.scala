import com.azul._
import scala.util.Using

object Example {
  def main(args: Array[String]): Unit =
    try {
      Using.Manager { use =>
        val client = use(SyncClient.connect("storage.azlin.io", "demo-0000-0000"))
        val space = use(client.openSpace("notes"))
        val folder = use(space.addSyncFolder("/home/user/Notes", "notes", SyncMode.TwoWay.value))
        val status = folder.status()
        println(s"waiting: ${status.getPending}, conflicts: ${status.getConflicts}")
        val report = folder.syncNow()
        println(s"sent ${report.getFilesUp} files")
        val phone = use(space.addSyncFolder("/home/user/Phone", "notes", SyncMode.TwoWay.value))
        val phoneReport = phone.syncNow()
        println(s"received ${phoneReport.getFilesDown} files, ${phoneReport.getBytesDown} bytes")
      }.get
    } catch {
      case err: RuntimeException =>
        System.err.println(s"sync error: ${err.getMessage}")
    }
}

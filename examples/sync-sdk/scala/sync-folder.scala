import com.azlinfs._
import scala.util.Using

object Example {
  def main(args: Array[String]): Unit =
    try {
      Using.Manager { use =>
        val client = use(SyncClient.connect("storage.azlin.io", "demo-0000-0000"))
        val space = use(client.openSpace("notes"))
        val folder = use(space.addSyncFolder("/home/user/Notes", "notes", SyncMode.TwoWay))
        val status = folder.status()
        println(s"waiting: ${status.getPending}, conflicts: ${status.getConflicts}")
        val run = folder.sync()
        println(s"sent ${run.getSent} files")
        val phone = use(space.addSyncFolder("/home/user/Phone", "notes", SyncMode.TwoWay))
        val phone_run = phone.sync()
        println(s"received ${phone_run.getReceived} files, conflicts: ${phone_run.getConflicts}")
      }.get
    } catch {
      case err: RuntimeException =>
        System.err.println(s"sync error: ${err.getMessage}")
    }
}

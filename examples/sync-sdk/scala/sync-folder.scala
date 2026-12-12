import com.azlin.sync._

object Example {
  def main(args: Array[String]): Unit = {
    val client = SyncClient.connect(
      "storage.azlin.io", "demo-0000-0000")
    val space = client.openSpace("notes")
    val folder = space.addSyncFolder(
      "/home/user/Notes",
      "notes",
      SyncMode.TwoWay.value)
    val status = folder.status()
    println(
      s"waiting: ${status.getPending}, " +
      s"conflicts: ${status.getConflicts}"
    )
    val report = folder.syncNow()
    println(s"sent ${report.getFilesUp} files")
    val phone = space.addSyncFolder(
      "/home/user/Phone",
      "notes",
      SyncMode.TwoWay.value)
    val phoneReport = phone.syncNow()
    println(
      s"received ${phoneReport.getFilesDown} files, " +
      s"${phoneReport.getBytesDown} bytes"
    )
  }
}

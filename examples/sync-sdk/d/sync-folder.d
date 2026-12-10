import azul;
import std.stdio : stderr, writeln;

void main()
{
    try
    {
        auto client = SyncClient.connect("storage.azlin.io", "demo-0000-0000");
        auto space = client.openSpace("notes");
        auto folder = space.addSyncFolder("/home/user/Notes", "notes", SyncMode.twoWay);
        auto status = folder.status();
        writeln("waiting: ", status.pending, ", conflicts: ", status.conflicts);
        auto report = folder.syncNow();
        writeln("sent ", report.filesUp, " files");
        auto phone = space.addSyncFolder("/home/user/Phone", "notes", SyncMode.twoWay);
        auto phoneReport = phone.syncNow();
        writeln("received ", phoneReport.filesDown, " files, ", phoneReport.bytesDown, " bytes");
    }
    catch (Exception err)
    {
        stderr.writeln("sync error: ", err.msg);
    }
}

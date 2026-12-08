import azlinfs;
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
        auto report = folder.sync();
        writeln("sent ", report.sent, " files");
        auto phone = space.addSyncFolder("/home/user/Phone", "notes", SyncMode.twoWay);
        auto phone_report = phone.sync();
        writeln("received ", phone_report.received, " files, conflicts: ", phone_report.conflicts);
    }
    catch (Exception err)
    {
        stderr.writeln("sync error: ", err.msg);
    }
}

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
        auto run = folder.sync();
        writeln("sent ", run.sent, " files");
        auto phone = space.addSyncFolder("/home/user/Phone", "notes", SyncMode.twoWay);
        auto phone_run = phone.sync();
        writeln("received ", phone_run.received, " files, conflicts: ", phone_run.conflicts);
    }
    catch (Exception err)
    {
        stderr.writeln("sync error: ", err.msg);
    }
}

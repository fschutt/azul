using System;
using Azlinfs;

try
{
    using var client = SyncClient.Connect("storage.azlin.io", "demo-0000-0000");
    using var space = client.OpenSpace("notes");
    using var folder = space.AddSyncFolder("/home/user/Notes", "notes", SyncMode.TwoWay);
    var status = folder.Status();
    Console.WriteLine($"waiting: {status.Pending}, conflicts: {status.Conflicts}");
    var report = folder.Sync();
    Console.WriteLine($"sent {report.Sent} files");
    using var phone = space.AddSyncFolder("/home/user/Phone", "notes", SyncMode.TwoWay);
    var phone_report = phone.Sync();
    Console.WriteLine($"received {phone_report.Received} files, conflicts: {phone_report.Conflicts}");
}
catch (Exception err)
{
    Console.Error.WriteLine($"sync error: {err.Message}");
}

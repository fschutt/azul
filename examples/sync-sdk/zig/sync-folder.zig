const std = @import("std");
const sync = @import("azlin_sync");

pub fn main() !void {
    var client = try sync.SyncClient.connect(
        "storage.azlin.io",
        "demo-0000-0000",
    );
    defer client.deinit();
    var space = try client.openSpace("notes");
    defer space.deinit();
    var folder = try space.addSyncFolder(
        "/home/user/Notes",
        "notes",
        sync.SyncMode.TwoWay,
    );
    defer folder.deinit();
    const status = folder.status();
    std.debug.print(
        "waiting: {d}, conflicts: {d}\n",
        .{ status.getPending(), status.getConflicts() },
    );
    const report = try folder.syncNow();
    std.debug.print(
        "sent {d} files\n",
        .{ report.getFilesUp() },
    );
    var phone = try space.addSyncFolder(
        "/home/user/Phone",
        "notes",
        sync.SyncMode.TwoWay,
    );
    defer phone.deinit();
    const phoneReport = try phone.syncNow();
    std.debug.print(
        "received {d} files, {d} bytes\n",
        .{
            phoneReport.getFilesDown(),
            phoneReport.getBytesDown(),
        },
    );
}

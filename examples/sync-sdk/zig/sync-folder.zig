const std = @import("std");
const azul = @import("azul.zig");

fn run() !void {
    var client = try azul.SyncClient.connect("storage.azlin.io", "demo-0000-0000");
    defer client.deinit();
    var space = try client.openSpace("notes");
    defer space.deinit();
    var folder = try space.addSyncFolder("/home/user/Notes", "notes", azul.SyncMode.TwoWay);
    defer folder.deinit();
    const status = folder.status();
    std.debug.print(
        "waiting: {d}, conflicts: {d}\n",
        .{ status.getPending(), status.getConflicts() }
    );
    const report = try folder.syncNow();
    std.debug.print("sent {d} files\n", .{ report.getFilesUp() });
    var phone = try space.addSyncFolder("/home/user/Phone", "notes", azul.SyncMode.TwoWay);
    defer phone.deinit();
    const phoneReport = try phone.syncNow();
    std.debug.print(
        "received {d} files, {d} bytes\n",
        .{ phoneReport.getFilesDown(), phoneReport.getBytesDown() }
    );
}

pub fn main() void {
    run() catch |err| {
        std.debug.print("sync error: {s}\n", .{@errorName(err)});
        std.process.exit(1);
    };
}

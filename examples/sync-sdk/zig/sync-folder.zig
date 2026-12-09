const std = @import("std");
const azlinfs = @import("azlinfs.zig");

fn run() !void {
    var client = try azlinfs.SyncClient.connect("storage.azlin.io", "demo-0000-0000");
    defer client.deinit();
    var space = try client.openSpace("notes");
    defer space.deinit();
    var folder = try space.addSyncFolder("/home/user/Notes", "notes", azlinfs.SyncMode.TwoWay);
    defer folder.deinit();
    const status = folder.status();
    std.debug.print("waiting: {d}, conflicts: {d}\n", .{ status.getPending(), status.getConflicts() });
    const report = try folder.syncNow();
    std.debug.print("sent {d} files\n", .{ report.getFilesUp() });
    var phone = try space.addSyncFolder("/home/user/Phone", "notes", azlinfs.SyncMode.TwoWay);
    defer phone.deinit();
    const phone_report = try phone.syncNow();
    std.debug.print("received {d} files, {d} bytes\n", .{ phone_report.getFilesDown(), phone_report.getBytesDown() });
}

pub fn main() void {
    run() catch |err| {
        std.debug.print("sync error: {s}\n", .{@errorName(err)});
        std.process.exit(1);
    };
}

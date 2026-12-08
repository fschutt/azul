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
    const run = try folder.sync();
    std.debug.print("sent {d} files\n", .{ run.getSent() });
    var phone = try space.addSyncFolder("/home/user/Phone", "notes", azlinfs.SyncMode.TwoWay);
    defer phone.deinit();
    const phone_run = try phone.sync();
    std.debug.print("received {d} files, conflicts: {d}\n", .{ phone_run.getReceived(), phone_run.getConflicts() });
}

pub fn main() void {
    run() catch |err| {
        std.debug.print("sync error: {s}\n", .{@errorName(err)});
        std.process.exit(1);
    };
}

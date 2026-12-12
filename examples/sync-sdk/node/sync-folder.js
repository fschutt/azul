const { SyncClient, SyncMode } = require('azlin_sync');

const client = SyncClient.connect(
  'storage.azlin.io',
  'demo-0000-0000',
);
const space = client.openSpace('notes');
const folder = space.addSyncFolder(
  '/home/user/Notes',
  'notes',
  SyncMode.TwoWay,
);
const status = folder.status();
console.log(
  `waiting: ${status.pending}, ` +
  `conflicts: ${status.conflicts}`
);
const report = folder.syncNow();
console.log(`sent ${report.filesUp} files`);
const phone = space.addSyncFolder(
  '/home/user/Phone',
  'notes',
  SyncMode.TwoWay,
);
const phoneReport = phone.syncNow();
console.log(
  `received ${phoneReport.filesDown} files, ` +
  `${phoneReport.bytesDown} bytes`
);

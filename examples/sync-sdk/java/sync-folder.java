import com.azlinfs.*;

public class Example {
    public static void main(String[] args) {
        try (SyncClient client = SyncClient.connect("storage.azlin.io", "demo-0000-0000");
             StorageSpace space = client.openSpace("notes");
             SyncFolder folder = space.addSyncFolder("/home/user/Notes", "notes", SyncMode.TwoWay)) {
            SyncStatus status = folder.status();
            System.out.println("waiting: " + status.getPending() + ", conflicts: " + status.getConflicts());
            StorageSyncReport report = folder.syncNow();
            System.out.println("sent " + report.getFilesUp() + " files");
            SyncFolder phone = space.addSyncFolder("/home/user/Phone", "notes", SyncMode.TwoWay);
            StorageSyncReport phone_report = phone.syncNow();
            System.out.println("received " + phone_report.getFilesDown() + " files, " + phone_report.getBytesDown() + " bytes");
        } catch (RuntimeException err) {
            System.err.println("sync error: " + err.getMessage());
        }
    }
}

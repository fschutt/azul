#include "azlin_sync.h"
#include <inttypes.h>
#include <stdio.h>

int main(void) {
    AzResultSyncClientSyncError client_r =
        AzSyncClient_connect(
            AZ_STR("storage.azlin.io"),
            AZ_STR("demo-0000-0000"));
    const AzSyncClient* client;
    AZ_LET_OK(AzResultSyncClientSyncError, &client_r,
              client, return 1);
    AzResultStorageSpaceSyncError space_r =
        AzSyncClient_openSpace(client, AZ_STR("notes"));
    const AzStorageSpace* space;
    AZ_LET_OK(AzResultStorageSpaceSyncError, &space_r,
              space, return 1);
    AzResultSyncFolderSyncError folder_r =
        AzStorageSpace_addSyncFolder(
            space,
            AZ_STR("/home/user/Notes"),
            AZ_STR("notes"),
            AzSyncMode_TwoWay);
    const AzSyncFolder* folder;
    AZ_LET_OK(AzResultSyncFolderSyncError, &folder_r,
              folder, return 1);
    AzSyncStatus status = AzSyncFolder_status(folder);
    printf(
        "waiting: %" PRIu64 ", conflicts: %" PRIu64
        "\n",
        status.pending, status.conflicts);
    AzResultStorageSyncReportSyncError report_r =
        AzSyncFolder_syncNow(folder);
    const AzStorageSyncReport* report;
    AZ_LET_OK(AzResultStorageSyncReportSyncError,
              &report_r, report, return 1);
    printf(
        "sent %" PRIu64 " files\n",
        report->files_up);
    AzResultSyncFolderSyncError phone_r =
        AzStorageSpace_addSyncFolder(
            space,
            AZ_STR("/home/user/Phone"),
            AZ_STR("notes"),
            AzSyncMode_TwoWay);
    const AzSyncFolder* phone;
    AZ_LET_OK(AzResultSyncFolderSyncError, &phone_r,
              phone, return 1);
    AzResultStorageSyncReportSyncError phone_report_r =
        AzSyncFolder_syncNow(phone);
    const AzStorageSyncReport* phone_report;
    AZ_LET_OK(AzResultStorageSyncReportSyncError,
              &phone_report_r, phone_report, return 1);
    printf(
        "received %" PRIu64 " files, %" PRIu64
        " bytes\n",
        phone_report->files_down,
        phone_report->bytes_down);
    AzResultStorageSyncReportSyncError_delete(
        &phone_report_r);
    AzResultSyncFolderSyncError_delete(&phone_r);
    AzResultStorageSyncReportSyncError_delete(
        &report_r);
    AzResultSyncFolderSyncError_delete(&folder_r);
    AzResultStorageSpaceSyncError_delete(&space_r);
    AzResultSyncClientSyncError_delete(&client_r);
    return 0;
}

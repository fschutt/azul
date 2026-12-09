#include "azlinfs.h"
#include <stdio.h>

static void put_string(FILE* out, const AzString* s) {
    AzU8Vec text = AzString_toCStr(s);
    fputs((const char*)text.ptr, out);
    AzU8Vec_delete(&text);
}

static int fail(const AzString* message) {
    fputs("sync error: ", stderr);
    put_string(stderr, message);
    fputc('\n', stderr);
    return 1;
}

int main(void) {
    AzResultSyncClientSyncError client_r = AzSyncClient_connect(AZ_STR("storage.azlin.io"), AZ_STR("demo-0000-0000"));
    const AzSyncClient* client;
    AZ_LET_OK(AzResultSyncClientSyncError, &client_r, client, return fail(&client_r.Err.payload.message));
    AzResultStorageSpaceSyncError space_r = AzSyncClient_openSpace(client, AZ_STR("notes"));
    const AzStorageSpace* space;
    AZ_LET_OK(AzResultStorageSpaceSyncError, &space_r, space, return fail(&space_r.Err.payload.message));
    AzResultSyncFolderSyncError folder_r = AzStorageSpace_addSyncFolder(space, AZ_STR("/home/user/Notes"), AZ_STR("notes"), AzSyncMode_TwoWay);
    const AzSyncFolder* folder;
    AZ_LET_OK(AzResultSyncFolderSyncError, &folder_r, folder, return fail(&folder_r.Err.payload.message));
    AzSyncStatus status = AzSyncFolder_status(folder);
    printf("waiting: %llu, conflicts: %llu\n", (unsigned long long)status.pending, (unsigned long long)status.conflicts);
    AzResultStorageSyncReportSyncError report_r = AzSyncFolder_syncNow(folder);
    const AzStorageSyncReport* report;
    AZ_LET_OK(AzResultStorageSyncReportSyncError, &report_r, report, return fail(&report_r.Err.payload.message));
    printf("sent %llu files\n", (unsigned long long)report->files_up);
    AzResultSyncFolderSyncError phone_r = AzStorageSpace_addSyncFolder(space, AZ_STR("/home/user/Phone"), AZ_STR("notes"), AzSyncMode_TwoWay);
    const AzSyncFolder* phone;
    AZ_LET_OK(AzResultSyncFolderSyncError, &phone_r, phone, return fail(&phone_r.Err.payload.message));
    AzResultStorageSyncReportSyncError phone_report_r = AzSyncFolder_syncNow(phone);
    const AzStorageSyncReport* phone_report;
    AZ_LET_OK(AzResultStorageSyncReportSyncError, &phone_report_r, phone_report, return fail(&phone_report_r.Err.payload.message));
    printf("received %llu files, %llu bytes\n", (unsigned long long)phone_report->files_down, (unsigned long long)phone_report->bytes_down);
    AzResultStorageSyncReportSyncError_delete(&phone_report_r);
    AzResultSyncFolderSyncError_delete(&phone_r);
    AzResultStorageSyncReportSyncError_delete(&report_r);
    AzResultSyncFolderSyncError_delete(&folder_r);
    AzResultStorageSpaceSyncError_delete(&space_r);
    AzResultSyncClientSyncError_delete(&client_r);
    return 0;
}

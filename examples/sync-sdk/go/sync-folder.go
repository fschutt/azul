package main

import (
	"fmt"

	"azlin.io/azlin_sync"
)

func main() {
	err := azlin_sync.LoadLibrary("")
	if err != nil {
		panic(err)
	}
	client, err := azlin_sync.SyncClientConnect(
		azlin_sync.Str("storage.azlin.io"),
		azlin_sync.Str("demo-0000-0000"),
	)
	if err != nil {
		panic(err)
	}
	space, err := client.OpenSpace(
		azlin_sync.Str("notes"),
	)
	if err != nil {
		panic(err)
	}
	folder, err := space.AddSyncFolder(
		azlin_sync.Str("/home/user/Notes"),
		azlin_sync.Str("notes"),
		azlin_sync.SyncMode_TwoWay,
	)
	if err != nil {
		panic(err)
	}
	status := folder.Status()
	fmt.Printf(
		"waiting: %d, conflicts: %d\n",
		status.Pending(), status.Conflicts(),
	)
	report, err := folder.SyncNow()
	if err != nil {
		panic(err)
	}
	fmt.Printf("sent %d files\n", report.FilesUp())
	phone, err := space.AddSyncFolder(
		azlin_sync.Str("/home/user/Phone"),
		azlin_sync.Str("notes"),
		azlin_sync.SyncMode_TwoWay,
	)
	if err != nil {
		panic(err)
	}
	phoneReport, err := phone.SyncNow()
	if err != nil {
		panic(err)
	}
	fmt.Printf(
		"received %d files, %d bytes\n",
		phoneReport.FilesDown(),
		phoneReport.BytesDown(),
	)
}

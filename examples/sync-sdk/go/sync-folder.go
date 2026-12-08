package main

import (
	"fmt"
	"os"

	azlinfs "azlin.io/fs/go"
)

func run() error {
	client, err := azlinfs.SyncClientConnect(azlinfs.Str("storage.azlin.io"), azlinfs.Str("demo-0000-0000"))
	if err != nil {
		return err
	}
	space, err := client.OpenSpace(azlinfs.Str("notes"))
	if err != nil {
		return err
	}
	folder, err := space.AddSyncFolder(azlinfs.Str("/home/user/Notes"), azlinfs.Str("notes"), azlinfs.SyncMode_TwoWay)
	if err != nil {
		return err
	}
	status := folder.Status()
	fmt.Printf("waiting: %d, conflicts: %d\n", status.GetPending(), status.GetConflicts())
	run, err := folder.Sync()
	if err != nil {
		return err
	}
	fmt.Printf("sent %d files\n", run.GetSent())
	phone, err := space.AddSyncFolder(azlinfs.Str("/home/user/Phone"), azlinfs.Str("notes"), azlinfs.SyncMode_TwoWay)
	if err != nil {
		return err
	}
	phone_run, err := phone.Sync()
	if err != nil {
		return err
	}
	fmt.Printf("received %d files, conflicts: %d\n", phone_run.GetReceived(), phone_run.GetConflicts())
	return nil
}

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, "sync error:", err)
		os.Exit(1)
	}
}

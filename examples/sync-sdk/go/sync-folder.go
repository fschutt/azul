package main

import (
	"fmt"
	"os"

	azul "azul.rs/ui/go"
)

func run() error {
	client, err := azul.SyncClientConnect(azul.Str("storage.azlin.io"), azul.Str("demo-0000-0000"))
	if err != nil {
		return err
	}
	space, err := client.OpenSpace(azul.Str("notes"))
	if err != nil {
		return err
	}
	folder, err := space.AddSyncFolder(azul.Str("/home/user/Notes"), azul.Str("notes"), azul.SyncMode_TwoWay)
	if err != nil {
		return err
	}
	status := folder.Status()
	fmt.Printf("waiting: %d, conflicts: %d\n", status.GetPending(), status.GetConflicts())
	report, err := folder.SyncNow()
	if err != nil {
		return err
	}
	fmt.Printf("sent %d files\n", report.GetFilesUp())
	phone, err := space.AddSyncFolder(azul.Str("/home/user/Phone"), azul.Str("notes"), azul.SyncMode_TwoWay)
	if err != nil {
		return err
	}
	phone_report, err := phone.SyncNow()
	if err != nil {
		return err
	}
	fmt.Printf("received %d files, %d bytes\n", phone_report.GetFilesDown(), phone_report.GetBytesDown())
	return nil
}

func main() {
	if err := azul.LoadLibrary(""); err != nil {
		panic(err)
	}
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, "sync error:", err)
		os.Exit(1)
	}
}

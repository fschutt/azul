module Main where

import AzlinSync
import qualified AzlinSync.StorageSpace as StorageSpace
import qualified AzlinSync.StorageSyncReport
  as StorageSyncReport
import qualified AzlinSync.SyncClient as SyncClient
import qualified AzlinSync.SyncFolder as SyncFolder
import qualified AzlinSync.SyncStatus as SyncStatus
import Control.Monad.IO.Class (liftIO)
import Control.Monad.Trans.Except
  (ExceptT (..), runExceptT)

main :: IO ()
main = runExceptT program
  >>= either (const (error "sync error")) pure

program :: ExceptT SyncError IO ()
program = do
  client <- ExceptT $
    SyncClient.connect "storage.azlin.io"
      "demo-0000-0000"
  space <- ExceptT (SyncClient.openSpace "notes" client)
  folder <- ExceptT $
    StorageSpace.addSyncFolder "/home/user/Notes"
      "notes" SyncMode_TwoWay space
  status <- liftIO (SyncFolder.status folder)
  statusPending <- liftIO (SyncStatus.getPending status)
  statusConflicts <- liftIO $
    SyncStatus.getConflicts status
  liftIO (putStrLn ("waiting: " ++ show statusPending ++
    ", conflicts: " ++ show statusConflicts))
  report <- ExceptT (SyncFolder.syncNow folder)
  reportFilesUp <- liftIO $
    StorageSyncReport.getFilesUp report
  liftIO (putStrLn ("sent " ++ show reportFilesUp ++
    " files"))
  phone <- ExceptT $
    StorageSpace.addSyncFolder "/home/user/Phone"
      "notes" SyncMode_TwoWay space
  phoneReport <- ExceptT (SyncFolder.syncNow phone)
  phoneReportFilesDown <- liftIO $
    StorageSyncReport.getFilesDown phoneReport
  phoneReportBytesDown <- liftIO $
    StorageSyncReport.getBytesDown phoneReport
  liftIO (putStrLn ("received " ++
    show phoneReportFilesDown ++ " files, " ++
    show phoneReportBytesDown ++ " bytes"))
  pure ()

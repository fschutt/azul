module Main where

import Azlinfs
import qualified Azlinfs.StorageSpace as StorageSpace
import qualified Azlinfs.StorageSyncReport as StorageSyncReport
import qualified Azlinfs.SyncClient as SyncClient
import qualified Azlinfs.SyncFolder as SyncFolder
import qualified Azlinfs.SyncStatus as SyncStatus
import Control.Monad.IO.Class (liftIO)
import Control.Monad.Trans.Except (ExceptT (..), runExceptT)
import System.IO (hPutStrLn, stderr)

run :: IO (Either SyncError ())
run = runExceptT $ do
  client <- ExceptT (SyncClient.connect "storage.azlin.io" "demo-0000-0000")
  space <- ExceptT (SyncClient.openSpace client "notes")
  folder <- ExceptT (StorageSpace.addSyncFolder space "/home/user/Notes" "notes" SyncMode_TwoWay)
  status <- liftIO (SyncFolder.status folder)
  statusPending <- liftIO (SyncStatus.getPending status)
  statusConflicts <- liftIO (SyncStatus.getConflicts status)
  liftIO (putStrLn ("waiting: " ++ show statusPending ++ ", conflicts: " ++ show statusConflicts))
  report <- ExceptT (SyncFolder.syncNow folder)
  reportFilesUp <- liftIO (StorageSyncReport.getFilesUp report)
  liftIO (putStrLn ("sent " ++ show reportFilesUp ++ " files"))
  phone <- ExceptT (StorageSpace.addSyncFolder space "/home/user/Phone" "notes" SyncMode_TwoWay)
  phone_report <- ExceptT (SyncFolder.syncNow phone)
  phone_reportFilesDown <- liftIO (StorageSyncReport.getFilesDown phone_report)
  phone_reportBytesDown <- liftIO (StorageSyncReport.getBytesDown phone_report)
  liftIO (putStrLn ("received " ++ show phone_reportFilesDown ++ " files, " ++ show phone_reportBytesDown ++ " bytes"))
  pure ()

main :: IO ()
main = run >>= either (\_ -> hPutStrLn stderr "sync error") pure

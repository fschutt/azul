module Main where

import Azul
import qualified Azul.StorageSpace as StorageSpace
import qualified Azul.StorageSyncReport as StorageSyncReport
import qualified Azul.SyncClient as SyncClient
import qualified Azul.SyncFolder as SyncFolder
import qualified Azul.SyncStatus as SyncStatus
import Control.Monad.IO.Class (liftIO)
import Control.Monad.Trans.Except (ExceptT (..), runExceptT)
import System.IO (hPutStrLn, stderr)

run :: IO (Either SyncError ())
run = runExceptT $ do
  client <- ExceptT (SyncClient.connect "storage.azlin.io" "demo-0000-0000")
  space <- ExceptT (SyncClient.openSpace "notes" client)
  folder <- ExceptT (StorageSpace.addSyncFolder "/home/user/Notes" "notes" SyncMode_TwoWay space)
  status <- liftIO (SyncFolder.status folder)
  statusPending <- liftIO (SyncStatus.getPending status)
  statusConflicts <- liftIO (SyncStatus.getConflicts status)
  liftIO (putStrLn ("waiting: " ++ show statusPending ++ ", conflicts: " ++ show statusConflicts))
  report <- ExceptT (SyncFolder.syncNow folder)
  reportFilesUp <- liftIO (StorageSyncReport.getFilesUp report)
  liftIO (putStrLn ("sent " ++ show reportFilesUp ++ " files"))
  phone <- ExceptT (StorageSpace.addSyncFolder "/home/user/Phone" "notes" SyncMode_TwoWay space)
  phoneReport <- ExceptT (SyncFolder.syncNow phone)
  phoneReportFilesDown <- liftIO (StorageSyncReport.getFilesDown phoneReport)
  phoneReportBytesDown <- liftIO (StorageSyncReport.getBytesDown phoneReport)
  liftIO (putStrLn ("received " ++ show phoneReportFilesDown ++ " files, " ++
    show phoneReportBytesDown ++ " bytes"))
  pure ()

main :: IO ()
main = run >>= either (\_ -> hPutStrLn stderr "sync error") pure

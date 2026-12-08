module Main where

import Azlinfs
import qualified Azlinfs.StorageSpace as StorageSpace
import qualified Azlinfs.SyncClient as SyncClient
import qualified Azlinfs.SyncFolder as SyncFolder
import qualified Azlinfs.SyncRun as SyncRun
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
  report <- ExceptT (SyncFolder.sync folder)
  reportSent <- liftIO (SyncRun.getSent report)
  liftIO (putStrLn ("sent " ++ show reportSent ++ " files"))
  phone <- ExceptT (StorageSpace.addSyncFolder space "/home/user/Phone" "notes" SyncMode_TwoWay)
  phone_report <- ExceptT (SyncFolder.sync phone)
  phone_reportReceived <- liftIO (SyncRun.getReceived phone_report)
  phone_reportConflicts <- liftIO (SyncRun.getConflicts phone_report)
  liftIO (putStrLn ("received " ++ show phone_reportReceived ++ " files, conflicts: " ++ show phone_reportConflicts))
  pure ()

main :: IO ()
main = run >>= either (\_ -> hPutStrLn stderr "sync error") pure

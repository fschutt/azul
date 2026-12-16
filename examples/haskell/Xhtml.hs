module Main where

import Azul
import qualified Azul.App as App
import qualified Azul.AppConfig as AppConfig
import qualified Azul.Dom as Dom
import qualified Azul.WindowCreateOptions
  as WindowCreateOptions
import qualified Azul.Xml as Xml
import Control.Exception (IOException, try)
import System.IO
  ( IOMode (ReadMode), hGetContents, hSetEncoding, utf8
  , withFile
  )

docPath :: FilePath
docPath = "../assets/spreadsheet.xhtml"

readUtf8 :: FilePath -> IO String
readUtf8 path = withFile path ReadMode $ \handle -> do
  hSetEncoding handle utf8
  contents <- hGetContents handle
  length contents `seq` pure contents

errorDom :: String -> IO Dom
errorDom message = do
  title <- Dom.createPWithText "XHTML load failed"
  heading <- Dom.createDiv
    >>= Dom.withCss
      ("font-size:20px;font-weight:bold;color:#a61b1b;"
        ++ "margin-bottom:8px;")
    >>= Dom.withChild title
  text <- Dom.createPWithText message
  detail <- Dom.createDiv
    >>= Dom.withCss "font-size:13px;color:#5f2120;"
    >>= Dom.withChild text
  Dom.createBody
    >>= Dom.withCss
      ("display:flex;flex-direction:column;padding:24px;"
        ++ "background:#fdf2f2;")
    >>= Dom.withChild heading
    >>= Dom.withChild detail

layout :: () -> LayoutCallbackInfo -> IO Dom
layout _ _ = do
  loaded <- try (readUtf8 docPath)
  case loaded of
    Left err -> errorDom (show (err :: IOException))
    Right src -> do
      parsed <- Xml.fromStr src
      either (errorDom . show) Dom.createFromParsedXml parsed

main :: IO ()
main = do
  window <- WindowCreateOptions.create layout
  AppConfig.create
    >>= App.create ()
    >>= App.run window

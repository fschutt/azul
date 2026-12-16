module Main where

import Azul
import qualified Azul.App as App
import qualified Azul.AppConfig as AppConfig
import qualified Azul.Dom as Dom
import qualified Azul.WindowCreateOptions
  as WindowCreateOptions
import Control.Monad (foldM)
import Data.List (isSuffixOf)
import Data.Maybe (fromMaybe)
import Numeric (showFFloat)
import Text.Printf (printf)
import Text.Read (readMaybe)

data Operation = Add | Subtract | Multiply | Divide

data Calculator = Calculator
  { display :: String
  , currentValue :: Double
  , pending :: Maybe (Operation, Double)
  , clearOnNextInput :: Bool
  }

type Action = Calculator -> Calculator

type Handler =
  Calculator -> CallbackInfo -> (Calculator, Update)

type Key = (String, Action, String)

initial :: Calculator
initial = Calculator "0" 0 Nothing False

toNumber :: String -> Double
toNumber text = fromMaybe 0 (readMaybe (closeDot text))
  where
    closeDot s = if "." `isSuffixOf` s then s ++ "0" else s

fromNumber :: Double -> String
fromNumber x
  | x == fromIntegral whole && abs x < 1e15 = show whole
  | otherwise = showFFloat Nothing rounded ""
  where
    whole = truncate x :: Integer
    rounded = read (printf "%.9e" x) :: Double

inputDigit :: String -> Action
inputDigit digit calc
  | display fresh == "0" && digit /= "." = update digit
  | digit == "." && '.' `elem` display fresh = fresh
  | otherwise = update (display fresh ++ digit)
  where
    fresh
      | clearOnNextInput calc = calc { display = "" }
      | otherwise = calc
    update text = fresh
      { display = text
      , currentValue = toNumber text
      , clearOnNextInput = False
      }

setOperation :: Operation -> Action
setOperation op calc = done
  { pending = Just (op, currentValue done)
  , clearOnNextInput = True
  }
  where
    done = calculate calc

calculate :: Action
calculate calc = case pending calc of
  Nothing -> calc
  Just (Divide, _) | currentValue calc == 0 ->
    calc
      { display = "Error"
      , pending = Nothing
      , clearOnNextInput = True
      }
  Just (op, left) -> finish (apply op left (currentValue calc))
  where
    apply Add = (+)
    apply Subtract = (-)
    apply Multiply = (*)
    apply Divide = (/)
    finish result = calc
      { display = fromNumber result
      , currentValue = result
      , pending = Nothing
      , clearOnNextInput = True
      }

clear :: Action
clear _ = initial

invertSign :: Action
invertSign calc = calc
  { currentValue = value
  , display = fromNumber value
  }
  where
    value = negate (currentValue calc)

percent :: Action
percent calc = calc
  { currentValue = value
  , display = fromNumber value
  }
  where
    value = currentValue calc / 100

press :: Action -> Handler
press action calc _ = (action calc, Update_RefreshDom)

click :: EventFilter
click = EventFilter_Hover HoverEventFilter_MouseUp

buttonStyle, operatorStyle, zeroStyle :: String
buttonStyle =
  "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;"
    ++ "display:flex;align-items:center;justify-content:center;"
operatorStyle =
  "background-color:#ff9f0a;color:white;font-size:24px;"
    ++ "display:flex;align-items:center;justify-content:center;"
zeroStyle =
  "background-color:#d1d1d6;color:#1d1d1f;font-size:24px;"
    ++ "display:flex;align-items:center;"
    ++ "justify-content:flex-start;padding-left:28px;"
    ++ "grid-column:span 2;"

keys :: [Key]
keys =
  [ ("C", clear, buttonStyle)
  , ("+/-", invertSign, buttonStyle)
  , ("%", percent, buttonStyle)
  , ("÷", setOperation Divide, operatorStyle)
  , ("7", inputDigit "7", buttonStyle)
  , ("8", inputDigit "8", buttonStyle)
  , ("9", inputDigit "9", buttonStyle)
  , ("×", setOperation Multiply, operatorStyle)
  , ("4", inputDigit "4", buttonStyle)
  , ("5", inputDigit "5", buttonStyle)
  , ("6", inputDigit "6", buttonStyle)
  , ("-", setOperation Subtract, operatorStyle)
  , ("1", inputDigit "1", buttonStyle)
  , ("2", inputDigit "2", buttonStyle)
  , ("3", inputDigit "3", buttonStyle)
  , ("+", setOperation Add, operatorStyle)
  , ("0", inputDigit "0", zeroStyle)
  , (".", inputDigit ".", buttonStyle)
  , ("=", calculate, operatorStyle)
  ]

withChildren :: [Dom] -> Dom -> IO Dom
withChildren children parent =
  foldM (flip Dom.withChild) parent children

button :: Key -> IO Dom
button (text, action, style) = do
  label <- Dom.createPWithText text
  Dom.createDiv
    >>= Dom.withCss style
    >>= Dom.withChild label
    >>= Dom.withCallbackWithModel click (press action)

layout :: Calculator -> LayoutCallbackInfo -> IO Dom
layout calc _ = do
  shown <- Dom.createPWithText (display calc)
  screen <- Dom.createDiv
    >>= Dom.withCss
      ("background-color:#2d2d2d;color:white;font-size:48px;"
        ++ "text-align:right;padding:20px;display:flex;"
        ++ "align-items:center;justify-content:flex-end;"
        ++ "min-height:80px;")
    >>= Dom.withChild shown
  buttons <- mapM button keys
  pad <- Dom.createDiv
    >>= Dom.withCss
      ("flex-grow:1;display:grid;"
        ++ "grid-template-columns:1fr 1fr 1fr 1fr;"
        ++ "grid-template-rows:1fr 1fr 1fr 1fr 1fr;gap:1px;"
        ++ "background-color:#666666;")
    >>= withChildren buttons
  Dom.createDiv
    >>= Dom.withCss
      ("height:100%;display:flex;flex-direction:column;"
        ++ "font-family:sans-serif;")
    >>= withChildren [screen, pad]

main :: IO ()
main = do
  window <- WindowCreateOptions.create layout
  AppConfig.create
    >>= App.create initial
    >>= App.run window
